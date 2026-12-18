use activitypub_federation::config::FederationConfig;
use actix_web::{
  Error, HttpMessage,
  body::MessageBody,
  dev::{Service, ServiceRequest, ServiceResponse, Transform, forward_ready},
  error::{ErrorInternalServerError, ErrorNotFound},
};
use core::future::Ready;
use futures_util::future::LocalBoxFuture;
use lemmy_api_utils::{
  context::LemmyContext, federation_config::FederationConfigProvider, tenant::TenantContext,
};
use lemmy_apub::{FEDERATION_HTTP_FETCH_LIMIT, VerifyUrlData};
use lemmy_apub_objects::objects::instance::ApubSite;
use lemmy_db_schema_file::newtypes::LocalSiteId;
use lemmy_db_views_site::SiteView;
use lemmy_utils::error::LemmyResult;
use std::{collections::HashMap, rc::Rc, sync::Arc, time::Duration};
use tokio::sync::{Notify, RwLock};

pub async fn build_federation_config(
  base_context: &LemmyContext,
  site_view: &SiteView,
  request_timeout: Option<Duration>,
) -> LemmyResult<FederationConfig<LemmyContext>> {
  let tenant = Arc::new(TenantContext {
    site_view: site_view.clone(),
    hostname: site_view.local_site.hostname.clone(),
    scheme: site_view.site.ap_id.scheme().to_string(),
  });
  let context = base_context.with_tenant(tenant.clone());

  let mut builder = FederationConfig::builder();
  builder
    .domain(tenant.hostname.clone())
    .app_data(context)
    .client(base_context.client().clone())
    .http_fetch_limit(FEDERATION_HTTP_FETCH_LIMIT)
    .debug(cfg!(debug_assertions))
    .http_signature_compat(true)
    .url_verifier(Box::new(VerifyUrlData(
      base_context.inner_pool().clone(),
      tenant.local_site().id,
    )));

  if let Some(timeout) = request_timeout {
    builder.request_timeout(timeout);
  }

  if tenant.site_view.local_site.federation_signed_fetch {
    let site: ApubSite = tenant.site_view.site.clone().into();
    builder.signed_fetch_actor(&site);
  }

  builder.build().await.map_err(Into::into)
}

pub async fn build_background_config(
  context: &LemmyContext,
) -> LemmyResult<FederationConfig<LemmyContext>> {
  let domain = context
    .settings()
    .bootstrap_hostname()
    .unwrap_or("localhost")
    .to_string();
  let mut builder = FederationConfig::builder();
  builder
    .domain(domain)
    .app_data(context.clone())
    .client(context.client().clone())
    .http_fetch_limit(0)
    .debug(cfg!(debug_assertions))
    .http_signature_compat(true);
  builder.build().await.map_err(Into::into)
}

pub struct FederationConfigService {
  configs: RwLock<HashMap<LocalSiteId, FederationConfig<LemmyContext>>>,
  base_context: LemmyContext,
  request_timeout: Option<Duration>,
  changed: Arc<Notify>,
}

impl FederationConfigService {
  pub fn new_with_notifier(
    base_context: LemmyContext,
    request_timeout: Option<Duration>,
    changed: Arc<Notify>,
  ) -> Self {
    Self {
      configs: RwLock::new(HashMap::new()),
      base_context,
      request_timeout,
      changed,
    }
  }
}

#[async_trait::async_trait]
impl FederationConfigProvider for FederationConfigService {
  async fn get_or_build(
    &self,
    site_view: &SiteView,
  ) -> LemmyResult<FederationConfig<LemmyContext>> {
    let local_site_id = site_view.local_site.id;
    let cached = self.configs.read().await.get(&local_site_id).cloned();
    if let Some(config) = cached {
      return Ok(config);
    }
    let config =
      build_federation_config(&self.base_context, site_view, self.request_timeout).await?;
    self
      .configs
      .write()
      .await
      .insert(local_site_id, config.clone());
    Ok(config)
  }

  async fn invalidate(&self, local_site_id: LocalSiteId) {
    self.configs.write().await.remove(&local_site_id);
    self.changed.notify_one();
  }

  async fn invalidate_all(&self) {
    self.configs.write().await.clear();
    self.changed.notify_one();
  }

  fn change_notifier(&self) -> Option<Arc<Notify>> {
    Some(self.changed.clone())
  }
}

fn is_federation_protocol_path(path: &str) -> bool {
  lemmy_apub::http::routes::is_federation_path(path) || path == "/.well-known/webfinger"
}

#[derive(Clone)]
pub struct TenantFederationMiddleware {
  configs: Arc<dyn FederationConfigProvider>,
}

impl TenantFederationMiddleware {
  pub fn new(configs: Arc<dyn FederationConfigProvider>) -> Self {
    TenantFederationMiddleware { configs }
  }
}

impl<S, B> Transform<S, ServiceRequest> for TenantFederationMiddleware
where
  S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
  S::Future: 'static,
  B: MessageBody + 'static,
{
  type Response = ServiceResponse<B>;
  type Error = Error;
  type Transform = TenantFederationService<S>;
  type InitError = ();
  type Future = Ready<Result<Self::Transform, Self::InitError>>;

  fn new_transform(&self, service: S) -> Self::Future {
    std::future::ready(Ok(TenantFederationService {
      service: Rc::new(service),
      configs: self.configs.clone(),
    }))
  }
}

pub struct TenantFederationService<S> {
  service: Rc<S>,
  configs: Arc<dyn FederationConfigProvider>,
}

impl<S, B> Service<ServiceRequest> for TenantFederationService<S>
where
  S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
  S::Future: 'static,
  B: 'static,
{
  type Response = ServiceResponse<B>;
  type Error = Error;
  type Future = LocalBoxFuture<'static, Result<Self::Response, Self::Error>>;

  forward_ready!(service);

  fn call(&self, req: ServiceRequest) -> Self::Future {
    let svc = self.service.clone();
    let configs = self.configs.clone();

    Box::pin(async move {
      let Some(tenant) = TenantContext::from_request_extensions(req.request()) else {
        return svc.call(req).await;
      };
      if is_federation_protocol_path(req.path()) && !tenant.local_site().federation_enabled {
        return Err(ErrorNotFound("federation disabled for site"));
      }
      let config = configs
        .get_or_build(&tenant.site_view)
        .await
        .map_err(ErrorInternalServerError)?;
      req.extensions_mut().insert(config);
      svc.call(req).await
    })
  }
}
