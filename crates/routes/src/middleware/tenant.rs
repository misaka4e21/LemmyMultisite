use actix_web::{
  Error, HttpMessage,
  body::MessageBody,
  dev::{Service, ServiceRequest, ServiceResponse, Transform, forward_ready},
  error::ErrorNotFound,
  http::header::HOST,
};
use core::future::Ready;
use futures_util::future::LocalBoxFuture;
use lemmy_api_utils::{context::LemmyContext, tenant::TenantContext};
use lemmy_utils::installation::is_installation_admin_path;
use std::rc::Rc;

#[derive(Clone)]
pub struct TenantMiddleware {
  context: LemmyContext,
}

impl TenantMiddleware {
  pub fn new(context: LemmyContext) -> Self {
    TenantMiddleware { context }
  }
}

impl<S, B> Transform<S, ServiceRequest> for TenantMiddleware
where
  S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
  S::Future: 'static,
  B: MessageBody + 'static,
{
  type Response = ServiceResponse<B>;
  type Error = Error;
  type Transform = TenantService<S>;
  type InitError = ();
  type Future = Ready<Result<Self::Transform, Self::InitError>>;

  fn new_transform(&self, service: S) -> Self::Future {
    std::future::ready(Ok(TenantService {
      service: Rc::new(service),
      context: self.context.clone(),
    }))
  }
}

pub struct TenantService<S> {
  service: Rc<S>,
  context: LemmyContext,
}

impl<S, B> Service<ServiceRequest> for TenantService<S>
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
    let context = self.context.clone();

    Box::pin(async move {
      if is_installation_admin_path(req.path()) {
        return svc.call(req).await;
      }
      let host = req
        .request()
        .headers()
        .get(HOST)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| ErrorNotFound("missing Host header"))?;

      let tenant = TenantContext::read_by_hostname(&mut context.pool(), host)
        .await
        .map_err(|_error| ErrorNotFound("unknown site hostname"))?;
      req.extensions_mut().insert(tenant.local_site().id);
      req.extensions_mut().insert(tenant);

      svc.call(req).await
    })
  }
}

#[cfg(test)]
mod tests {
  use super::TenantMiddleware;
  use actix_web::{
    App, HttpResponse,
    test::{self, TestRequest},
    web,
  };
  use lemmy_api_utils::context::LemmyContext;

  #[actix_web::test]
  async fn installation_paths_skip_tenant_resolution() {
    let context = LemmyContext::init_test_context().await.app_data().clone();
    let app = test::init_service(
      App::new()
        .wrap(TenantMiddleware::new(context))
        .route(
          "/api/v4/installation/sites",
          web::get().to(|| async { HttpResponse::Ok().finish() }),
        )
        .route(
          "/api/v4/site",
          web::get().to(|| async { HttpResponse::Ok().finish() }),
        ),
    )
    .await;

    let response = test::call_service(
      &app,
      TestRequest::get()
        .uri("/api/v4/installation/sites")
        .to_request(),
    )
    .await;
    assert!(response.status().is_success());

    let result = test::try_call_service(
      &app,
      TestRequest::get()
        .uri("/api/v4/site")
        .insert_header(("Host", "unknown.example"))
        .to_request(),
    )
    .await;
    assert!(result.is_err());
  }
}
