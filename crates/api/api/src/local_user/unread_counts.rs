use activitypub_federation::config::Data;
use actix_web::web::Json;
use lemmy_api_utils::{
  context::LemmyContext,
  tenant::TenantContext,
  utils::{check_community_mod_of_any_or_admin_action, is_admin},
};
use lemmy_db_schema::source::community_invitation::CommunityInvitation;
use lemmy_db_views_community_follower_approval::PendingFollowerView;
use lemmy_db_views_local_user::LocalUserView;
use lemmy_db_views_notification::NotificationView;
use lemmy_db_views_registration_applications::RegistrationApplicationView;
use lemmy_db_views_report_combined::ReportCombinedViewInternal;
use lemmy_db_views_site::api::UnreadCountsResponse;
use lemmy_utils::error::LemmyResult;

pub async fn get_unread_counts(
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
  tenant: TenantContext,
) -> LemmyResult<Json<UnreadCountsResponse>> {
  let person = &local_user_view.person;
  let show_bot_accounts = local_user_view.local_user.show_bot_accounts;

  let notification_count =
    NotificationView::get_unread_count(&mut context.pool(), person, show_bot_accounts).await?;
  let community_invitation_count =
    CommunityInvitation::count_pending(&mut context.pool(), person.id, tenant.local_site().id)
      .await?;

  // Community mods get additional counts for reports and pending follows for private communities.
  let (report_count, pending_follow_count) =
    if check_community_mod_of_any_or_admin_action(&local_user_view, &mut context.pool())
      .await
      .is_ok()
    {
      (
        Some(
          ReportCombinedViewInternal::get_report_count(&mut context.pool(), &local_user_view)
            .await?,
        ),
        Some(PendingFollowerView::count_approval_required(&mut context.pool(), person.id).await?),
      )
    } else {
      (None, None)
    };

  // Admins also get the number of unread registration applications.
  let registration_application_count = if is_admin(&local_user_view).is_ok() {
    let local_site = tenant.local_site();
    let verified_email_only = local_site.email_verification_required;
    Some(
      RegistrationApplicationView::get_unread_count(
        &mut context.pool(),
        local_site.id,
        verified_email_only,
      )
      .await?,
    )
  } else {
    None
  };

  Ok(Json(UnreadCountsResponse {
    notification_count,
    community_invitation_count,
    report_count,
    pending_follow_count,
    registration_application_count,
  }))
}
