use actix_web::web::{Data, Json, Query};
use lemmy_api_utils::{context::LemmyContext, tenant::TenantContext, utils::is_admin};
use lemmy_db_views_local_user::{LocalUserView, api::AdminListUsers, impls::LocalUserQuery};
use lemmy_diesel_utils::pagination::PagedResponse;
use lemmy_utils::error::{LemmyErrorType, LemmyResult};

pub async fn admin_list_users(
  Query(data): Query<AdminListUsers>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
  tenant: TenantContext,
) -> LemmyResult<Json<PagedResponse<LocalUserView>>> {
  // Make sure user is an admin
  is_admin(&local_user_view)?;

  let ip = match data.ip.as_deref() {
    Some(value) => Some(
      lemmy_db_views_local_user::api::parse_ip_net(value)
        .ok_or(LemmyErrorType::InvalidIpAddress)?,
    ),
    None => None,
  };
  let registration_ip = match data.registration_ip.as_deref() {
    Some(value) => Some(
      lemmy_db_views_local_user::api::parse_ip_net(value)
        .ok_or(LemmyErrorType::InvalidIpAddress)?,
    ),
    None => None,
  };

  let users = LocalUserQuery {
    local_site_id: tenant.local_site().id,
    search_term: data.search_term,
    banned_only: data.banned_only,
    ip,
    registration_ip,
    same_ip_person_id: data.same_ip_person_id,
    exclude_person_id: None,
    page_cursor: data.page_cursor,
    limit: data.limit,
    sort: data.sort,
  }
  .list(&mut context.pool())
  .await?;

  Ok(Json(users))
}
