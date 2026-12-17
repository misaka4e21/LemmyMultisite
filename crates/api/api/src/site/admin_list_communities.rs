use actix_web::web::{Data, Json, Query};
use lemmy_api_utils::{context::LemmyContext, tenant::TenantContext, utils::is_admin};
use lemmy_db_views_community::{
  AdminCommunityView, api::AdminListCommunities, impls::AdminCommunityQuery,
};
use lemmy_db_views_local_user::LocalUserView;
use lemmy_diesel_utils::pagination::PagedResponse;
use lemmy_utils::error::LemmyResult;

pub async fn admin_list_communities(
  Query(data): Query<AdminListCommunities>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
  tenant: TenantContext,
) -> LemmyResult<Json<PagedResponse<AdminCommunityView>>> {
  is_admin(&local_user_view)?;

  let communities = AdminCommunityQuery {
    local_site_id: tenant.local_site().id,
    scope: data.view.unwrap_or_default(),
    search_term: data.search_term,
    page_cursor: data.page_cursor,
    limit: data.limit,
  }
  .list(&mut context.pool())
  .await?;

  Ok(Json(communities))
}
