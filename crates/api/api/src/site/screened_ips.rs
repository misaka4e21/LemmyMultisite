use actix_web::{
  HttpRequest,
  web::{Data, Json, Path, Query},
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
  screened_ip::{ScreenedIp, ScreenedIpInsertForm, ScreenedIpUpdateForm},
};
use lemmy_db_schema_file::enums::{AdminActionKind, ScreenedIpAction};
use lemmy_db_views_local_user::LocalUserView;
use lemmy_db_views_site::api::{
  CreateScreenedIp, EditScreenedIp, ListScreenedIps, ScreenedIpView, SuccessResponse,
};
use lemmy_diesel_utils::connection::get_conn;
use lemmy_utils::error::{LemmyError, LemmyErrorType, LemmyResult};
use serde_json::json;
use std::{net::IpAddr, str::FromStr};

fn parse_rule(value: &str) -> LemmyResult<IpNet> {
  let value = value.trim();
  if let Ok(ip) = IpAddr::from_str(value) {
    return Ok(IpNet::from(ip));
  }
  if let Ok(net) = IpNet::from_str(value) {
    return Ok(net.trunc());
  }
  if let Some((addr, prefix)) = value.split_once('/')
    && let (Ok(ip), Ok(prefix)) = (IpAddr::from_str(addr), prefix.parse::<u8>())
    && let Ok(net) = IpNet::new(ip, prefix)
  {
    return Ok(net.trunc());
  }
  Err(LemmyErrorType::InvalidIpAddress.into())
}

fn view(rule: ScreenedIp) -> ScreenedIpView {
  ScreenedIpView {
    id: rule.id,
    ip_address: rule.ip_address,
    action: rule.action,
    match_count: rule.match_count,
    last_match_at: rule.last_match_at,
    created_at: rule.created_at,
  }
}

fn details(rule: &ScreenedIp) -> serde_json::Value {
  json!({
    "ip_address": rule.ip_address.to_string(),
    "action": rule.action,
  })
}

pub async fn list_screened_ips(
  Query(data): Query<ListScreenedIps>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
  tenant: TenantContext,
) -> LemmyResult<Json<Vec<ScreenedIpView>>> {
  is_admin(&local_user_view)?;
  let filter = data.filter.as_deref().map(parse_rule).transpose()?;
  let limit = data.limit.unwrap_or(200).clamp(1, 200);
  let rules =
    ScreenedIp::list_for_site(&mut context.pool(), tenant.local_site().id, filter, limit).await?;
  Ok(Json(rules.into_iter().map(view).collect()))
}

pub async fn create_screened_ip(
  Json(data): Json<CreateScreenedIp>,
  req: HttpRequest,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
  tenant: TenantContext,
) -> LemmyResult<Json<ScreenedIpView>> {
  is_admin(&local_user_view)?;
  let local_site = tenant.local_site();
  let ip_address = parse_rule(&data.ip_address)?;
  if ScreenedIp::exists(
    &mut context.pool(),
    local_site.id,
    ip_address,
    data.action,
    None,
  )
  .await?
  {
    return Err(LemmyErrorType::ScreenedIpRuleExists.into());
  }

  let insert_form = ScreenedIpInsertForm {
    local_site_id: local_site.id,
    ip_address,
    action: data.action,
  };
  let actor_ip = client_ip(&req).map(IpNet::from);
  let mut pool = context.pool();
  let conn = &mut get_conn(&mut pool).await?;
  let rule = conn
    .transaction::<ScreenedIp, LemmyError, _>(async |conn| {
      let rule = ScreenedIp::create_in_conn(conn, &insert_form).await?;
      let audit = AdminActionLogInsertForm {
        local_site_id: local_site.id,
        actor_person_id: Some(local_user_view.person.id),
        actor_name: &local_user_view.person.name,
        target_person_id: None,
        target_name: None,
        action: AdminActionKind::CreateScreenedIp,
        reason: None,
        ip_address: actor_ip,
        details: details(&rule),
      };
      AdminActionLog::create_in_conn(conn, &audit).await?;
      Ok(rule)
    })
    .await?;
  Ok(Json(view(rule)))
}

pub async fn edit_screened_ip(
  id: Path<i32>,
  Json(data): Json<EditScreenedIp>,
  req: HttpRequest,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
  tenant: TenantContext,
) -> LemmyResult<Json<ScreenedIpView>> {
  is_admin(&local_user_view)?;
  let local_site = tenant.local_site();
  let id = id.into_inner();
  let current = ScreenedIp::read_for_site(&mut context.pool(), id, local_site.id).await?;
  let ip_address = data
    .ip_address
    .as_deref()
    .map(parse_rule)
    .transpose()?
    .unwrap_or(current.ip_address);
  let action = data.action.unwrap_or(current.action);

  if current.action == ScreenedIpAction::AllowAdmin
    && action != ScreenedIpAction::AllowAdmin
    && local_site.admin_ip_allowlist_enabled
    && ScreenedIp::count_allow_admin(&mut context.pool(), local_site.id, Some(id)).await? == 0
  {
    return Err(LemmyErrorType::ScreenedIpLastAllowAdminRule.into());
  }
  if ScreenedIp::exists(
    &mut context.pool(),
    local_site.id,
    ip_address,
    action,
    Some(id),
  )
  .await?
  {
    return Err(LemmyErrorType::ScreenedIpRuleExists.into());
  }

  let update_form = ScreenedIpUpdateForm {
    ip_address: Some(ip_address),
    action: Some(action),
    updated_at: Some(Some(time::OffsetDateTime::now_utc())),
  };
  let previous = details(&current);
  let actor_ip = client_ip(&req).map(IpNet::from);
  let mut pool = context.pool();
  let conn = &mut get_conn(&mut pool).await?;
  let rule = conn
    .transaction::<ScreenedIp, LemmyError, _>(async |conn| {
      let rule = ScreenedIp::update_in_conn(conn, id, local_site.id, &update_form).await?;
      let audit = AdminActionLogInsertForm {
        local_site_id: local_site.id,
        actor_person_id: Some(local_user_view.person.id),
        actor_name: &local_user_view.person.name,
        target_person_id: None,
        target_name: None,
        action: AdminActionKind::UpdateScreenedIp,
        reason: None,
        ip_address: actor_ip,
        details: json!({ "previous": previous, "new": details(&rule) }),
      };
      AdminActionLog::create_in_conn(conn, &audit).await?;
      Ok(rule)
    })
    .await?;
  Ok(Json(view(rule)))
}

pub async fn delete_screened_ip(
  id: Path<i32>,
  req: HttpRequest,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
  tenant: TenantContext,
) -> LemmyResult<Json<SuccessResponse>> {
  is_admin(&local_user_view)?;
  let local_site = tenant.local_site();
  let id = id.into_inner();
  let rule = ScreenedIp::read_for_site(&mut context.pool(), id, local_site.id).await?;
  if rule.action == ScreenedIpAction::AllowAdmin
    && local_site.admin_ip_allowlist_enabled
    && ScreenedIp::count_allow_admin(&mut context.pool(), local_site.id, Some(id)).await? == 0
  {
    return Err(LemmyErrorType::ScreenedIpLastAllowAdminRule.into());
  }

  let removed = details(&rule);
  let actor_ip = client_ip(&req).map(IpNet::from);
  let mut pool = context.pool();
  let conn = &mut get_conn(&mut pool).await?;
  conn
    .transaction::<(), LemmyError, _>(async |conn| {
      ScreenedIp::delete_in_conn(conn, id, local_site.id).await?;
      let audit = AdminActionLogInsertForm {
        local_site_id: local_site.id,
        actor_person_id: Some(local_user_view.person.id),
        actor_name: &local_user_view.person.name,
        target_person_id: None,
        target_name: None,
        action: AdminActionKind::DeleteScreenedIp,
        reason: None,
        ip_address: actor_ip,
        details: json!({ "removed": removed }),
      };
      AdminActionLog::create_in_conn(conn, &audit).await?;
      Ok(())
    })
    .await?;
  Ok(Json(SuccessResponse::default()))
}

#[cfg(test)]
mod tests {
  use super::parse_rule;
  use ipnet::IpNet;
  use lemmy_utils::error::LemmyErrorType;

  #[test]
  fn canonicalizes_addresses_and_ranges() {
    assert_eq!(
      "203.0.113.9/32".parse::<IpNet>().unwrap(),
      parse_rule("203.0.113.9").unwrap()
    );
    assert_eq!(
      "203.0.113.0/24".parse::<IpNet>().unwrap(),
      parse_rule("203.0.113.9/24").unwrap()
    );
    assert!(
      parse_rule("not-an-ip")
        .is_err_and(|error| error.error_type == LemmyErrorType::InvalidIpAddress)
    );
  }
}
