use crate::context::LemmyContext;
use activitypub_federation::config::FederationConfig;
use async_trait::async_trait;
use lemmy_db_schema_file::newtypes::LocalSiteId;
use lemmy_db_views_site::SiteView;
use lemmy_utils::error::LemmyResult;
use std::sync::Arc;
use tokio::sync::Notify;

#[async_trait]
pub trait FederationConfigProvider: Send + Sync {
  async fn get_or_build(&self, site_view: &SiteView)
  -> LemmyResult<FederationConfig<LemmyContext>>;

  async fn invalidate(&self, local_site_id: LocalSiteId);

  async fn invalidate_all(&self);

  fn change_notifier(&self) -> Option<Arc<Notify>> {
    None
  }
}
