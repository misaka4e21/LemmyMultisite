use actix_web::{
  HttpRequest,
  web::{Data, Json, Path},
};
use diesel_async::AsyncConnection;
use ipnet::IpNet;
use lemmy_api_utils::{
  context::LemmyContext,
  tenant::TenantContext,
  utils::{client_ip, is_admin},
};
use lemmy_db_schema::source::{
  admin_action_log::{AdminActionLog, AdminActionLogInsertForm},
  local_user::{LocalUser, LocalUserUpdateForm},
};
use lemmy_db_schema_file::PersonId;
use lemmy_db_schema_file::enums::AdminActionKind;
use lemmy_db_views_local_user::LocalUserView;
use lemmy_db_views_site::api::SuccessResponse;
use lemmy_diesel_utils::connection::get_conn;
use lemmy_utils::error::{LemmyError, LemmyResult};
use serde_json::json;

pub async fn admin_disable_user_totp(
  person_id: Path<PersonId>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
  tenant: TenantContext,
  req: HttpRequest,
) -> LemmyResult<Json<SuccessResponse>> {
  is_admin(&local_user_view)?;
  let person_id = person_id.into_inner();
  let target =
    LocalUserView::read_person_for_site(&mut context.pool(), person_id, tenant.local_site().id)
      .await?;
  LocalUser::is_higher_admin_check(
    &mut context.pool(),
    local_user_view.person.id,
    vec![person_id],
  )
  .await?;

  let update_form = LocalUserUpdateForm {
    totp_2fa_secret: Some(None),
    totp_2fa_enabled: Some(false),
    ..Default::default()
  };
  let audit_form = AdminActionLogInsertForm {
    local_site_id: tenant.local_site().id,
    actor_person_id: Some(local_user_view.person.id),
    actor_name: &local_user_view.person.name,
    target_person_id: Some(target.person.id),
    target_name: Some(&target.person.name),
    action: AdminActionKind::DisableTwoFactor,
    reason: None,
    ip_address: client_ip(&req).map(IpNet::from),
    details: json!({ "target_person_id": target.person.id.0 }),
  };
  let mut pool = context.pool();
  let conn = &mut get_conn(&mut pool).await?;
  conn
    .transaction::<(), LemmyError, _>(async |conn| {
      LocalUser::update_for_site_in_conn(
        conn,
        target.local_user.id,
        tenant.local_site().id,
        &update_form,
      )
      .await?;
      AdminActionLog::create_in_conn(conn, &audit_form).await?;
      Ok(())
    })
    .await?;

  Ok(Json(SuccessResponse::default()))
}
