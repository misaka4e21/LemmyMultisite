use crate::community::do_follow_community;
use activitypub_federation::config::Data;
use actix_web::web::Json;
use lemmy_api_utils::{
  context::LemmyContext,
  utils::{check_community_user_action, check_local_user_banned_or_deleted},
};
use lemmy_db_schema::source::post::PostActions;
use lemmy_db_schema_file::enums::PostNotificationsMode;
use lemmy_db_views_local_user::LocalUserView;
use lemmy_db_views_post::{PostView, api::EditPostNotifications};
use lemmy_db_views_site::api::SuccessResponse;
use lemmy_utils::error::LemmyResult;

pub async fn edit_post_notifications(
  Json(data): Json<EditPostNotifications>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
) -> LemmyResult<Json<SuccessResponse>> {
  check_local_user_banned_or_deleted(&local_user_view)?;
  let post_view = PostView::read(
    &mut context.pool(),
    data.post_id,
    Some(&local_user_view.local_user),
    local_user_view.person.instance_id,
    false,
  )
  .await?;
  check_community_user_action(
    &local_user_view,
    &post_view.community,
    &mut context.pool(),
  )
  .await?;
  PostActions::update_notification_state(
    data.post_id,
    local_user_view.person.id,
    data.mode,
    &mut context.pool(),
  )
  .await?;

  // To get notifications for a remote community, the user needs to follow it over federation.
  // Do this automatically here to avoid confusion.
  if data.mode == PostNotificationsMode::AllComments {
    if !post_view.community.local {
      do_follow_community(post_view.community, &local_user_view, true, &context).await?;
    }
  }
  Ok(Json(SuccessResponse::default()))
}
