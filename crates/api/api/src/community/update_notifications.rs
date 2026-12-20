use crate::community::do_follow_community;
use activitypub_federation::config::Data;
use actix_web::web::Json;
use lemmy_api_utils::{
  context::LemmyContext,
  utils::{
    check_community_user_action, check_local_user_banned_or_deleted,
  },
};
use lemmy_db_schema::source::community::CommunityActions;
use lemmy_db_schema_file::enums::CommunityNotificationsMode;
use lemmy_db_views_community::{CommunityView, api::EditCommunityNotifications};
use lemmy_db_views_local_user::LocalUserView;
use lemmy_db_views_site::api::SuccessResponse;
use lemmy_utils::error::LemmyResult;

pub async fn edit_community_notifications(
  Json(data): Json<EditCommunityNotifications>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
) -> LemmyResult<Json<SuccessResponse>> {
  check_local_user_banned_or_deleted(&local_user_view)?;
  let community = CommunityView::read(
    &mut context.pool(),
    data.community_id,
    Some(&local_user_view.local_user),
    false,
    local_user_view.local_user.local_site_id,
  )
  .await?
  .community;
  check_community_user_action(&local_user_view, &community, &mut context.pool()).await?;
  CommunityActions::update_notification_state(
    data.community_id,
    local_user_view.person.id,
    data.mode,
    &mut context.pool(),
  )
  .await?;

  // To get notifications for a remote community, the user needs to follow it over federation.
  // Do this automatically here to avoid confusion.
  if data.mode == CommunityNotificationsMode::AllPostsAndComments
    || data.mode == CommunityNotificationsMode::AllPosts
  {
    if !community.local {
      do_follow_community(community, &local_user_view, true, &context).await?;
    }
  }

  Ok(Json(SuccessResponse::default()))
}
