use actix_web::web::{Data, Json, Path, Query};
use lemmy_api_utils::{context::LemmyContext, tenant::TenantContext, utils::is_admin};
use lemmy_db_schema::source::login_token::LoginToken;
use lemmy_db_schema_file::PersonId;
use lemmy_db_views_local_user::{
  LocalUserView,
  api::{AdminSameIp, AdminSameIpResponse},
  impls::LocalUserQuery,
};
use lemmy_utils::error::LemmyResult;

pub async fn admin_same_ip(
  person_id: Path<PersonId>,
  Query(data): Query<AdminSameIp>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
  tenant: TenantContext,
) -> LemmyResult<Json<AdminSameIpResponse>> {
  is_admin(&local_user_view)?;
  let person_id = person_id.into_inner();
  let target =
    LocalUserView::read_person_for_site(&mut context.pool(), person_id, tenant.local_site().id)
      .await?;
  let Some(ip) = LoginToken::latest_non_feed_ip(&mut context.pool(), target.local_user.id).await?
  else {
    return Ok(Json(AdminSameIpResponse {
      users: vec![],
      next_page: None,
      prev_page: None,
      total: 0,
    }));
  };

  let limit = Some(data.limit.unwrap_or(50).clamp(1, 100));
  let page = LocalUserQuery {
    local_site_id: tenant.local_site().id,
    ip: Some(ip),
    exclude_person_id: Some(person_id),
    page_cursor: data.page_cursor,
    limit,
    ..Default::default()
  }
  .list(&mut context.pool())
  .await?;
  let total = LocalUserQuery {
    local_site_id: tenant.local_site().id,
    ip: Some(ip),
    exclude_person_id: Some(person_id),
    limit,
    ..Default::default()
  }
  .count(&mut context.pool())
  .await?;

  Ok(Json(AdminSameIpResponse {
    users: page.items,
    next_page: page.next_page,
    prev_page: page.prev_page,
    total,
  }))
}
