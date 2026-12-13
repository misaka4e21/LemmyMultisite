use actix_web::web::{Data, Json, Query};
use lemmy_api_utils::{context::LemmyContext, tenant::TenantContext, utils::is_admin};
use lemmy_db_schema::impls::admin_action_log::AdminActionLogQuery;
use lemmy_db_views_local_user::{
  LocalUserView,
  api::{AdminActionLogView, AdminSecurityLogs},
};
use lemmy_diesel_utils::pagination::PagedResponse;
use lemmy_utils::error::LemmyResult;

pub async fn admin_list_security_logs(
  Query(data): Query<AdminSecurityLogs>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
  tenant: TenantContext,
) -> LemmyResult<Json<PagedResponse<AdminActionLogView>>> {
  is_admin(&local_user_view)?;

  let logs = AdminActionLogQuery {
    local_site_id: tenant.local_site().id,
    target_person_id: data.target_person_id,
    action: data.action,
    page_cursor: data.page_cursor,
    limit: data.limit,
  }
  .list(&mut context.pool())
  .await?;

  let items: Vec<AdminActionLogView> = logs
    .items
    .into_iter()
    .map(|log| AdminActionLogView {
      id: log.id,
      local_site_id: log.local_site_id,
      actor_person_id: log.actor_person_id,
      actor_name: log.actor_name,
      target_person_id: log.target_person_id,
      target_name: log.target_name,
      action: log.action,
      reason: log.reason,
      ip_address: log.ip_address,
      details: log.details,
      created_at: log.created_at,
    })
    .collect();
  Ok(Json(PagedResponse {
    items,
    next_page: logs.next_page,
    prev_page: logs.prev_page,
  }))
}
