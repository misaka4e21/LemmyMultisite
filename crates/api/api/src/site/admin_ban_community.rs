use actix_web::web::{Data, Json};
use diesel::{ExpressionMethods, QueryDsl};
use diesel_async::{AsyncConnection, RunQueryDsl};
use lemmy_api_utils::{context::LemmyContext, tenant::TenantContext, utils::is_admin};
use lemmy_db_schema::{
  impls::presence::community_site_exists,
  source::{
    community::Community,
    community_ban::{CommunityBan, CommunityBanForm},
    modlog::{Modlog, ModlogInsertForm},
  },
};
use lemmy_db_schema_file::schema::community_ban;
use lemmy_db_views_community::{AdminCommunityView, api::AdminBanCommunity};
use lemmy_db_views_local_user::LocalUserView;
use lemmy_diesel_utils::{connection::get_conn, traits::Crud};
use lemmy_utils::{
  error::{LemmyError, LemmyErrorType, LemmyResult},
  utils::validation::is_valid_body_field,
};

pub async fn admin_ban_community(
  Json(data): Json<AdminBanCommunity>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
  tenant: TenantContext,
) -> LemmyResult<Json<AdminCommunityView>> {
  is_admin(&local_user_view)?;

  let site_id = tenant.local_site().id;
  let reason = data.reason.trim().to_string();
  if reason.is_empty() {
    return Err(LemmyErrorType::InvalidBodyField.into());
  }
  is_valid_body_field(&reason, false)?;

  let community = Community::read(&mut context.pool(), data.community_id).await?;
  if community.origin_local_site_id == Some(site_id) {
    return Err(LemmyErrorType::CannotBanLocalCommunity.into());
  }
  if !community_site_exists(&mut context.pool(), site_id, community.id).await? {
    return Err(LemmyErrorType::NotFound.into());
  }

  let requested_banned = data.banned;
  let pool = &mut context.pool();
  let conn = &mut get_conn(pool).await?;
  let banned = conn
    .transaction::<bool, LemmyError, _>(async |conn| {
      let already_banned = diesel::select(diesel::dsl::exists(
        community_ban::table
          .filter(community_ban::local_site_id.eq(site_id))
          .filter(community_ban::community_id.eq(community.id)),
      ))
      .get_result::<bool>(conn)
      .await?;

      if already_banned == requested_banned {
        return Ok(already_banned);
      }

      if requested_banned {
        CommunityBan::ban(
          &mut conn.into(),
          &CommunityBanForm::new(site_id, community.id),
        )
        .await?;
      } else {
        CommunityBan::unban(&mut conn.into(), site_id, community.id).await?;
      }

      let form = ModlogInsertForm::admin_ban_community(
        &local_user_view.person,
        &community,
        requested_banned,
        &reason,
      );
      Modlog::create(&mut conn.into(), &[form]).await?;
      Ok(requested_banned)
    })
    .await?;

  Ok(Json(AdminCommunityView { community, banned }))
}
