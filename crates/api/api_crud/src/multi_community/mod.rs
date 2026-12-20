use activitypub_federation::config::Data;
use lemmy_api_utils::{
  context::LemmyContext,
  send_activity::{ActivityChannel, SendActivityData},
};
use lemmy_db_schema::{
  impls::presence::multi_community_site_exists,
  source::{multi_community::MultiCommunity, person::Person},
};
use lemmy_db_schema_file::newtypes::LocalSiteId;
use lemmy_db_views_local_user::LocalUserView;
use lemmy_diesel_utils::connection::DbPool;
use lemmy_utils::error::{LemmyErrorType, LemmyResult};

pub mod create;
pub mod create_entry;
pub mod delete_entry;
pub mod list;
pub mod update;

/// Check that current user is creator of multi-comm and can modify it.
async fn check_multi_community_creator(
  pool: &mut DbPool<'_>,
  multi: &MultiCommunity,
  local_user_view: &LocalUserView,
  local_site_id: LocalSiteId,
) -> LemmyResult<()> {
  if !multi_community_site_exists(pool, local_site_id, multi.id).await? {
    return Err(LemmyErrorType::NotFound.into());
  }
  if multi.local
    && local_user_view.local_user.admin
    && multi.origin_local_site_id == Some(local_site_id)
  {
    Ok(())
  } else if multi.creator_id != local_user_view.person.id {
    Err(LemmyErrorType::MultiCommunityUpdateWrongUser.into())
  } else {
    Ok(())
  }
}

fn send_federation_update(
  multi: MultiCommunity,
  person: Person,
  context: &Data<LemmyContext>,
) -> LemmyResult<()> {
  ActivityChannel::submit_activity(
    SendActivityData::UpdateMultiCommunity(multi, person),
    context,
  )
}
