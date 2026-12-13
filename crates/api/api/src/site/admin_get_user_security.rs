use actix_web::web::{Data, Json, Path};
use lemmy_api_utils::{context::LemmyContext, tenant::TenantContext, utils::is_admin};
use lemmy_db_schema::source::{login_token::LoginToken, user_ip_history::UserIpHistory};
use lemmy_db_schema_file::PersonId;
use lemmy_db_views_local_user::{
  LocalUserView,
  api::{AdminLoginSessionView, AdminUserSecurityView, UserIpHistoryView},
};
use lemmy_utils::error::LemmyResult;
use time::OffsetDateTime;

fn to_time(value: chrono::DateTime<chrono::Utc>) -> OffsetDateTime {
  value
    .timestamp_nanos_opt()
    .and_then(|nanos| OffsetDateTime::from_unix_timestamp_nanos(i128::from(nanos)).ok())
    .unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

pub async fn admin_get_user_security(
  person_id: Path<PersonId>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
  tenant: TenantContext,
) -> LemmyResult<Json<AdminUserSecurityView>> {
  is_admin(&local_user_view)?;

  let user = LocalUserView::read_person_for_site(
    &mut context.pool(),
    person_id.into_inner(),
    tenant.local_site().id,
  )
  .await?;

  let history = UserIpHistory::list_for_user(&mut context.pool(), user.local_user.id).await?;
  let sessions = LoginToken::list_recent(&mut context.pool(), user.local_user.id, 100).await?;
  let last_ip = user
    .local_user
    .last_ip
    .or_else(|| sessions.first().and_then(|session| session.ip_address));
  let sessions = sessions
    .into_iter()
    .map(|session| AdminLoginSessionView {
      published_at: to_time(session.published_at),
      ip: session.ip,
      user_agent: session.user_agent,
    })
    .collect();

  Ok(Json(AdminUserSecurityView {
    totp_2fa_enabled: user.local_user.totp_2fa_enabled,
    email_verified: user.local_user.email_verified,
    accepted_application: user.local_user.accepted_application,
    registration_ip: user.local_user.registration_ip,
    user,
    last_ip,
    ip_history: history
      .into_iter()
      .map(|row| UserIpHistoryView {
        ip_address: row.ip_address,
        first_seen_at: row.first_seen_at,
        last_seen_at: row.last_seen_at,
      })
      .collect(),
    sessions,
  }))
}
