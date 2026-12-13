#![expect(clippy::indexing_slicing)]

use super::{
  admin_disable_user_totp::admin_disable_user_totp,
  admin_get_user::admin_get_user,
  admin_get_user_security::admin_get_user_security,
  admin_list_security_logs::admin_list_security_logs,
  admin_list_users::admin_list_users,
  admin_logout_user::admin_logout_user,
  admin_same_ip::admin_same_ip,
  oauth_tenant_tests::site_context,
  screened_ips::{create_screened_ip, delete_screened_ip, edit_screened_ip, list_screened_ips},
};
use crate::local_user::login::login;
use actix_web::test::TestRequest;
use actix_web::web::{Json, Path, Query};
use ipnet::IpNet;
use lemmy_api_utils::context::LemmyContext;
use lemmy_api_crud::user::create::{authenticate_with_oauth, register};
use lemmy_db_schema::{
  impls::admin_action_log::AdminActionLogQuery,
  source::{
    admin_action_log::{AdminActionLog, AdminActionLogInsertForm},
    instance::{Instance, InstanceActions, InstanceBanForm},
    local_site::{LocalSite, LocalSiteInsertForm},
    local_site_rate_limit::{LocalSiteRateLimit, LocalSiteRateLimitInsertForm},
    local_user::{LocalUser, LocalUserInsertForm, LocalUserUpdateForm},
    login_token::{LoginToken, LoginTokenCreateForm},
    person::{Person, PersonInsertForm},
    screened_ip::{ScreenedIp, ScreenedIpInsertForm},
    site::{Site, SiteUpsertForm},
    user_ip_history::UserIpHistory,
  },
  test_data::TestData,
  traits::{ApubActor, Bannable},
};
use lemmy_db_schema_file::{
  InstanceId,
  enums::{AdminActionKind, ScreenedIpAction},
  newtypes::{LocalSiteId, OAuthProviderId},
};
use lemmy_db_views_local_user::{
  LocalUserView,
  api::{AdminListUsers, AdminSameIp, AdminSecurityLogs},
  impls::LocalUserQuery,
};
use lemmy_db_views_registration_applications::api::Register;
use lemmy_db_views_site::api::{
  AuthenticateWithOauth, CreateScreenedIp, EditScreenedIp, ListScreenedIps, Login,
};
use lemmy_diesel_utils::{connection::get_conn, sensitive::SensitiveString, traits::Crud};
use lemmy_utils::error::{LemmyErrorType, LemmyResult};
use serde_json::json;
use serial_test::serial;
use std::net::IpAddr;

async fn create_site_user(
  pool: &mut lemmy_diesel_utils::connection::DbPool<'_>,
  instance_id: InstanceId,
  local_site_id: LocalSiteId,
  name: &str,
  email: &str,
  admin: bool,
) -> LemmyResult<LocalUserView> {
  let person = Person::create(
    pool,
    &PersonInsertForm {
      local: Some(true),
      origin_local_site_id: Some(local_site_id),
      ..PersonInsertForm::test_form(instance_id, name)
    },
  )
  .await?;
  let local_user_form = if admin {
    LocalUserInsertForm {
      local_site_id,
      email: Some(email.to_string()),
      ..LocalUserInsertForm::test_form_admin(person.id)
    }
  } else {
    LocalUserInsertForm {
      local_site_id,
      email: Some(email.to_string()),
      ..LocalUserInsertForm::test_form(person.id)
    }
  };
  LocalUser::create(pool, &local_user_form, vec![]).await?;
  LocalUserView::read_person_for_site(pool, person.id, local_site_id).await
}

async fn create_second_site(
  pool: &mut lemmy_diesel_utils::connection::DbPool<'_>,
) -> LemmyResult<(Instance, LocalSite)> {
  let instance = Instance::read_or_create(pool, "admin-user-second.example").await?;
  let site = Site::create(
    pool,
    &SiteUpsertForm::new("second site".into(), instance.id),
  )
  .await?;
  let system_person = Person::create(
    pool,
    &PersonInsertForm::test_form(instance.id, "admin_user_system"),
  )
  .await?;
  let local_site = LocalSite::create(
    pool,
    &LocalSiteInsertForm::new(site.id, system_person.id, instance.domain.clone()),
  )
  .await?;
  LocalSiteRateLimit::create(pool, &LocalSiteRateLimitInsertForm::new(local_site.id)).await?;
  Ok((instance, local_site))
}

#[actix_web::test]
#[serial]
async fn admin_user_search_and_detail_are_site_scoped() -> LemmyResult<()> {
  let base = LemmyContext::init_test_context().await;
  let pool = &mut base.pool();
  let first = TestData::create(pool).await?;
  let first_admin = create_site_user(
    pool,
    first.instance.id,
    first.local_site.id,
    "admin_user_first",
    "admin-first@example.com",
    true,
  )
  .await?;
  let matching_first = create_site_user(
    pool,
    first.instance.id,
    first.local_site.id,
    "needle_first",
    "needle-first@example.com",
    false,
  )
  .await?;
  let matching_second_first_site = create_site_user(
    pool,
    first.instance.id,
    first.local_site.id,
    "needle_second",
    "needle-second@example.com",
    false,
  )
  .await?;
  let non_admin = create_site_user(
    pool,
    first.instance.id,
    first.local_site.id,
    "ordinary_user",
    "ordinary@example.com",
    false,
  )
  .await?;
  let (second_instance, second_local_site) = create_second_site(pool).await?;
  let other_tenant_match = create_site_user(
    pool,
    second_instance.id,
    second_local_site.id,
    "needle_other_tenant",
    "needle-other@example.com",
    false,
  )
  .await?;

  let (context, tenant) = site_context(&base, first.local_site.id).await?;
  let web_context = actix_web::web::Data::new(context.app_data().clone());
  let admin_list = admin_list_users(
    Query(AdminListUsers {
      search_term: Some("NEEDLE".into()),
      limit: Some(1),
      ..Default::default()
    }),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await?
  .0;
  assert_eq!(admin_list.items.len(), 1);
  assert!(admin_list.next_page.is_some());
  assert_ne!(admin_list.items[0].person.id, other_tenant_match.person.id);

  let repeated_first_page = admin_list_users(
    Query(AdminListUsers {
      search_term: Some("NEEDLE".into()),
      limit: Some(1),
      ..Default::default()
    }),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await?
  .0;
  assert_eq!(
    repeated_first_page.items[0].person.id,
    admin_list.items[0].person.id
  );

  let second_page = admin_list_users(
    Query(AdminListUsers {
      search_term: Some("NEEDLE".into()),
      page_cursor: admin_list.next_page,
      limit: Some(1),
      ..Default::default()
    }),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await?
  .0;
  assert_eq!(second_page.items.len(), 1);
  assert_ne!(
    admin_list.items[0].person.id,
    second_page.items[0].person.id
  );
  assert!(
    [
      matching_first.person.id,
      matching_second_first_site.person.id
    ]
    .contains(&admin_list.items[0].person.id)
  );
  assert!(
    [
      matching_first.person.id,
      matching_second_first_site.person.id
    ]
    .contains(&second_page.items[0].person.id)
  );

  InstanceActions::ban(
    pool,
    &InstanceBanForm::new(matching_first.person.id, first.instance.id, None),
  )
  .await?;
  let banned_search = LocalUserQuery {
    local_site_id: first.local_site.id,
    search_term: Some("needle".into()),
    banned_only: Some(true),
    ..Default::default()
  }
  .list(pool)
  .await?;
  assert_eq!(banned_search.items.len(), 1);
  assert_eq!(banned_search.items[0].person.id, matching_first.person.id);

  let detail = admin_get_user(
    Path::from(first_admin.person.id),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await?
  .0;
  assert_eq!(detail.person.id, first_admin.person.id);
  assert!(detail.local_user.admin);

  let non_admin_result = admin_get_user(
    Path::from(matching_first.person.id),
    web_context.clone(),
    non_admin,
    tenant.clone(),
  )
  .await;
  assert!(non_admin_result.is_err_and(|error| error.error_type == LemmyErrorType::NotAnAdmin));

  let cross_site_result = admin_get_user(
    Path::from(other_tenant_match.person.id),
    web_context,
    first_admin,
    tenant,
  )
  .await;
  assert!(cross_site_result.is_err_and(|error| error.error_type == LemmyErrorType::NotFound));

  Instance::delete(pool, second_instance.id).await?;
  first.delete(pool).await
}

async fn create_login_token(
  pool: &mut lemmy_diesel_utils::connection::DbPool<'_>,
  user_id: lemmy_db_schema_file::newtypes::LocalUserId,
  ip: &str,
  feed_only: bool,
) -> LemmyResult<LoginToken> {
  let address = ip.parse::<IpAddr>()?;
  LoginToken::create(
    pool,
    &LoginTokenCreateForm {
      token: SensitiveString::from(format!("{user_id:?}-{ip}-{feed_only}")),
      user_id,
      ip: Some(address.to_string()),
      ip_address: Some(IpNet::from(address)),
      user_agent: Some("admin-user-test".into()),
      feed_only,
    },
  )
  .await
}

#[actix_web::test]
#[serial]
async fn admin_security_views_and_ip_filters_are_site_scoped() -> LemmyResult<()> {
  let base = LemmyContext::init_test_context().await;
  let pool = &mut base.pool();
  let first = TestData::create(pool).await?;
  let first_admin = create_site_user(
    pool,
    first.instance.id,
    first.local_site.id,
    "security_admin",
    "security-admin@example.com",
    true,
  )
  .await?;
  let target = create_site_user(
    pool,
    first.instance.id,
    first.local_site.id,
    "security_target",
    "security-target@example.com",
    false,
  )
  .await?;
  let same_ip = create_site_user(
    pool,
    first.instance.id,
    first.local_site.id,
    "security_same_ip",
    "security-same@example.com",
    false,
  )
  .await?;
  let same_ip_two = create_site_user(
    pool,
    first.instance.id,
    first.local_site.id,
    "security_same_two",
    "security-same-two@example.com",
    false,
  )
  .await?;
  let other_ip = create_site_user(
    pool,
    first.instance.id,
    first.local_site.id,
    "security_other_ip",
    "security-other-ip@example.com",
    false,
  )
  .await?;
  let (second_instance, second_site) = create_second_site(pool).await?;
  let other_tenant = create_site_user(
    pool,
    second_instance.id,
    second_site.id,
    "security_tenant",
    "security-other-tenant@example.com",
    false,
  )
  .await?;

  create_login_token(pool, target.local_user.id, "203.0.113.7", false).await?;
  create_login_token(pool, same_ip.local_user.id, "203.0.113.7", false).await?;
  create_login_token(pool, same_ip_two.local_user.id, "203.0.113.7", false).await?;
  create_login_token(pool, other_ip.local_user.id, "198.51.100.1", false).await?;
  create_login_token(pool, other_tenant.local_user.id, "203.0.113.7", false).await?;
  LocalUser::update_for_site(
    pool,
    target.local_user.id,
    first.local_site.id,
    &LocalUserUpdateForm {
      registration_ip: Some(Some("198.51.100.5/32".parse()?)),
      ..Default::default()
    },
  )
  .await?;
  UserIpHistory::record(pool, target.local_user.id, "203.0.113.7/32".parse()?, 10).await?;

  let (context, tenant) = site_context(&base, first.local_site.id).await?;
  let web_context = actix_web::web::Data::new(context.app_data().clone());

  let security = admin_get_user_security(
    Path::from(target.person.id),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await?
  .0;
  assert_eq!(security.sessions.len(), 1);
  assert_eq!(Some("203.0.113.7/32".parse::<IpNet>()?), security.last_ip);
  assert_eq!(
    Some("198.51.100.5/32".parse::<IpNet>()?),
    security.registration_ip
  );
  assert_eq!(1, security.ip_history.len());
  assert_eq!(
    "203.0.113.7/32".parse::<IpNet>()?,
    security.ip_history[0].ip_address
  );
  assert!(!security.totp_2fa_enabled);
  assert!(!security.email_verified);

  let non_admin = admin_get_user_security(
    Path::from(target.person.id),
    web_context.clone(),
    target.clone(),
    tenant.clone(),
  )
  .await;
  assert!(non_admin.is_err_and(|error| error.error_type == LemmyErrorType::NotAnAdmin));

  let cross_site = admin_get_user_security(
    Path::from(other_tenant.person.id),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await;
  assert!(cross_site.is_err_and(|error| error.error_type == LemmyErrorType::NotFound));

  let exact = admin_list_users(
    Query(AdminListUsers {
      ip: Some("203.0.113.7".into()),
      limit: Some(10),
      ..Default::default()
    }),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await?
  .0;
  assert_eq!(exact.items.len(), 3);
  assert!(
    exact
      .items
      .iter()
      .all(|user| user.person.id != other_tenant.person.id)
  );
  assert!(
    exact
      .items
      .iter()
      .all(|user| user.person.id != other_ip.person.id)
  );

  let range = admin_list_users(
    Query(AdminListUsers {
      ip: Some("203.0.113.0/24".into()),
      limit: Some(10),
      ..Default::default()
    }),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await?
  .0;
  assert_eq!(range.items.len(), 3);

  let by_registration = admin_list_users(
    Query(AdminListUsers {
      registration_ip: Some("198.51.100.5".into()),
      limit: Some(10),
      ..Default::default()
    }),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await?
  .0;
  assert_eq!(1, by_registration.items.len());
  assert_eq!(by_registration.items[0].person.id, target.person.id);

  let same_ip_list = admin_list_users(
    Query(AdminListUsers {
      same_ip_person_id: Some(target.person.id),
      limit: Some(10),
      ..Default::default()
    }),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await?
  .0;
  assert_eq!(same_ip_list.items.len(), 2);
  assert!([same_ip.person.id, same_ip_two.person.id].contains(&same_ip_list.items[0].person.id));

  let same_ip_view = admin_same_ip(
    Path::from(target.person.id),
    Query(AdminSameIp {
      limit: Some(1),
      ..Default::default()
    }),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await?
  .0;
  assert_eq!(same_ip_view.total, 2);
  assert_eq!(same_ip_view.users.len(), 1);
  assert!(same_ip_view.next_page.is_some());

  let second_page = admin_same_ip(
    Path::from(target.person.id),
    Query(AdminSameIp {
      page_cursor: same_ip_view.next_page.clone(),
      limit: Some(1),
    }),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await?
  .0;
  assert_eq!(second_page.total, 2);
  assert_eq!(second_page.users.len(), 1);
  assert_ne!(
    same_ip_view.users[0].person.id,
    second_page.users[0].person.id
  );

  let invalid = admin_list_users(
    Query(AdminListUsers {
      ip: Some("not-an-ip".into()),
      ..Default::default()
    }),
    web_context,
    first_admin,
    tenant,
  )
  .await;
  assert!(invalid.is_err_and(|error| error.error_type == LemmyErrorType::InvalidIpAddress));

  Instance::delete(pool, second_instance.id).await?;
  first.delete(pool).await
}

#[actix_web::test]
#[serial]
async fn admin_logout_user_revokes_target_sessions() -> LemmyResult<()> {
  let base = LemmyContext::init_test_context().await;
  let pool = &mut base.pool();
  let first = TestData::create(pool).await?;
  let first_admin = create_site_user(
    pool,
    first.instance.id,
    first.local_site.id,
    "logout_admin",
    "logout-admin@example.com",
    true,
  )
  .await?;
  let target = create_site_user(
    pool,
    first.instance.id,
    first.local_site.id,
    "logout_target",
    "logout-target@example.com",
    false,
  )
  .await?;
  let other = create_site_user(
    pool,
    first.instance.id,
    first.local_site.id,
    "logout_other",
    "logout-other@example.com",
    false,
  )
  .await?;
  let target_normal = create_login_token(pool, target.local_user.id, "203.0.113.8", false).await?;
  let target_feed = create_login_token(pool, target.local_user.id, "203.0.113.9", true).await?;
  let other_normal = create_login_token(pool, other.local_user.id, "203.0.113.10", false).await?;

  let (context, tenant) = site_context(&base, first.local_site.id).await?;
  let web_context = actix_web::web::Data::new(context.app_data().clone());
  admin_logout_user(
    Path::from(target.person.id),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
    TestRequest::default()
      .peer_addr("203.0.113.20:443".parse().unwrap())
      .to_http_request(),
  )
  .await?;

  assert!(
    LoginToken::validate(pool, target.local_user.id, &target_normal.token, false)
      .await
      .is_err()
  );
  assert!(
    LoginToken::validate(pool, target.local_user.id, &target_feed.token, true)
      .await
      .is_err()
  );
  LoginToken::validate(pool, other.local_user.id, &other_normal.token, false).await?;

  let audit = AdminActionLogQuery {
    local_site_id: first.local_site.id,
    target_person_id: Some(target.person.id),
    action: Some(AdminActionKind::LogoutUser),
    ..Default::default()
  }
  .list(pool)
  .await?;
  assert_eq!(1, audit.items.len());
  assert_eq!(first_admin.person.name, audit.items[0].actor_name);
  assert_eq!(Some(target.person.name.clone()), audit.items[0].target_name);

  let non_admin = admin_logout_user(
    Path::from(other.person.id),
    web_context,
    target,
    tenant,
    TestRequest::default().to_http_request(),
  )
  .await;
  assert!(non_admin.is_err_and(|error| error.error_type == LemmyErrorType::NotAnAdmin));

  first.delete(pool).await
}

#[actix_web::test]
#[serial]
async fn admin_disable_user_totp_clears_secret_and_checks_rank() -> LemmyResult<()> {
  let base = LemmyContext::init_test_context().await;
  let pool = &mut base.pool();
  let first = TestData::create(pool).await?;
  let higher_admin = create_site_user(
    pool,
    first.instance.id,
    first.local_site.id,
    "totp_higher_admin",
    "totp-higher@example.com",
    true,
  )
  .await?;
  let lower_admin = create_site_user(
    pool,
    first.instance.id,
    first.local_site.id,
    "totp_lower_admin",
    "totp-lower@example.com",
    true,
  )
  .await?;
  let target = create_site_user(
    pool,
    first.instance.id,
    first.local_site.id,
    "totp_target",
    "totp-target@example.com",
    false,
  )
  .await?;

  LocalUser::update_for_site(
    pool,
    target.local_user.id,
    first.local_site.id,
    &LocalUserUpdateForm {
      totp_2fa_enabled: Some(true),
      totp_2fa_secret: Some(Some("secret".into())),
      ..Default::default()
    },
  )
  .await?;

  let (context, tenant) = site_context(&base, first.local_site.id).await?;
  let web_context = actix_web::web::Data::new(context.app_data().clone());
  admin_disable_user_totp(
    Path::from(target.person.id),
    web_context.clone(),
    lower_admin.clone(),
    tenant.clone(),
    TestRequest::default()
      .peer_addr("203.0.113.21:443".parse().unwrap())
      .to_http_request(),
  )
  .await?;

  let audit = AdminActionLogQuery {
    local_site_id: first.local_site.id,
    target_person_id: Some(target.person.id),
    action: Some(AdminActionKind::DisableTwoFactor),
    ..Default::default()
  }
  .list(pool)
  .await?;
  assert_eq!(1, audit.items.len());

  let after =
    LocalUserView::read_person_for_site(pool, target.person.id, first.local_site.id).await?;
  assert!(!after.local_user.totp_2fa_enabled);
  assert!(after.local_user.totp_2fa_secret.is_none());

  admin_disable_user_totp(
    Path::from(target.person.id),
    web_context.clone(),
    lower_admin.clone(),
    tenant.clone(),
    TestRequest::default().to_http_request(),
  )
  .await?;

  let audit_after = AdminActionLogQuery {
    local_site_id: first.local_site.id,
    target_person_id: Some(target.person.id),
    action: Some(AdminActionKind::DisableTwoFactor),
    ..Default::default()
  }
  .list(pool)
  .await?;
  assert_eq!(2, audit_after.items.len());

  let higher_target = admin_disable_user_totp(
    Path::from(higher_admin.person.id),
    web_context,
    lower_admin,
    tenant,
    TestRequest::default().to_http_request(),
  )
  .await;
  assert!(higher_target.is_err_and(|error| error.error_type == LemmyErrorType::NotHigherAdmin));

  first.delete(pool).await
}

#[actix_web::test]
#[serial]
async fn admin_security_logs_are_site_scoped() -> LemmyResult<()> {
  let base = LemmyContext::init_test_context().await;
  let pool = &mut base.pool();
  let first = TestData::create(pool).await?;
  let first_admin = create_site_user(
    pool,
    first.instance.id,
    first.local_site.id,
    "log_admin",
    "log-admin@example.com",
    true,
  )
  .await?;
  let non_admin = create_site_user(
    pool,
    first.instance.id,
    first.local_site.id,
    "log_non_admin",
    "log-non-admin@example.com",
    false,
  )
  .await?;
  let (second_instance, second_site) = create_second_site(pool).await?;

  let first_form = AdminActionLogInsertForm {
    local_site_id: first.local_site.id,
    actor_person_id: Some(first_admin.person.id),
    actor_name: &first_admin.person.name,
    target_person_id: Some(non_admin.person.id),
    target_name: Some(&non_admin.person.name),
    action: AdminActionKind::LogoutUser,
    reason: None,
    ip_address: None,
    details: json!({ "site": "first" }),
  };
  let second_form = AdminActionLogInsertForm {
    local_site_id: second_site.id,
    actor_person_id: Some(first_admin.person.id),
    actor_name: &first_admin.person.name,
    target_person_id: Some(non_admin.person.id),
    target_name: Some(&non_admin.person.name),
    action: AdminActionKind::LogoutUser,
    reason: None,
    ip_address: None,
    details: json!({ "site": "second" }),
  };
  let conn = &mut get_conn(pool).await?;
  AdminActionLog::create_in_conn(conn, &first_form).await?;
  AdminActionLog::create_in_conn(conn, &second_form).await?;
  drop(first_form);
  drop(second_form);

  let (context, tenant) = site_context(&base, first.local_site.id).await?;
  let web_context = actix_web::web::Data::new(context.app_data().clone());
  let logs = admin_list_security_logs(
    Query(AdminSecurityLogs::default()),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await?
  .0;
  assert_eq!(1, logs.items.len());
  assert_eq!(first.local_site.id, logs.items[0].local_site_id);

  let denied = admin_list_security_logs(
    Query(AdminSecurityLogs::default()),
    web_context,
    non_admin,
    tenant,
  )
  .await;
  assert!(denied.is_err_and(|error| error.error_type == LemmyErrorType::NotAnAdmin));

  Instance::delete(pool, second_instance.id).await?;
  first.delete(pool).await
}

#[actix_web::test]
#[serial]
async fn screened_ip_crud_is_site_scoped_and_audited() -> LemmyResult<()> {
  let base = LemmyContext::init_test_context().await;
  let pool = &mut base.pool();
  let first = TestData::create(pool).await?;
  let first_admin = create_site_user(
    pool,
    first.instance.id,
    first.local_site.id,
    "screened_admin",
    "screened-admin@example.com",
    true,
  )
  .await?;
  let (second_instance, second_site) = create_second_site(pool).await?;
  let conn = &mut get_conn(pool).await?;
  let second_rule = ScreenedIp::create_in_conn(
    conn,
    &ScreenedIpInsertForm {
      local_site_id: second_site.id,
      ip_address: "192.0.2.0/24".parse()?,
      action: ScreenedIpAction::Block,
    },
  )
  .await?;

  let (context, tenant) = site_context(&base, first.local_site.id).await?;
  let web_context = actix_web::web::Data::new(context.app_data().clone());
  let created = create_screened_ip(
    Json(CreateScreenedIp {
      ip_address: "203.0.113.9".into(),
      action: ScreenedIpAction::Block,
    }),
    TestRequest::default().to_http_request(),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await?
  .0;
  assert_eq!("203.0.113.9/32".parse::<IpNet>()?, created.ip_address);

  let duplicate = create_screened_ip(
    Json(CreateScreenedIp {
      ip_address: "203.0.113.9/32".into(),
      action: ScreenedIpAction::Block,
    }),
    TestRequest::default().to_http_request(),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await;
  assert!(duplicate.is_err_and(|error| error.error_type == LemmyErrorType::ScreenedIpRuleExists));

  let list = list_screened_ips(
    Query(ListScreenedIps::default()),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await?
  .0;
  assert_eq!(1, list.len());
  assert_eq!(created.id, list[0].id);

  let updated = edit_screened_ip(
    Path::from(created.id),
    Json(EditScreenedIp {
      action: Some(ScreenedIpAction::Allow),
      ..Default::default()
    }),
    TestRequest::default().to_http_request(),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await?
  .0;
  assert_eq!(ScreenedIpAction::Allow, updated.action);

  let cross_site = edit_screened_ip(
    Path::from(second_rule.id),
    Json(EditScreenedIp {
      action: Some(ScreenedIpAction::Allow),
      ..Default::default()
    }),
    TestRequest::default().to_http_request(),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await;
  assert!(cross_site.is_err_and(|error| error.error_type == LemmyErrorType::NotFound));

  let cross_delete = delete_screened_ip(
    Path::from(second_rule.id),
    TestRequest::default().to_http_request(),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await;
  assert!(cross_delete.is_err_and(|error| error.error_type == LemmyErrorType::NotFound));

  delete_screened_ip(
    Path::from(created.id),
    TestRequest::default().to_http_request(),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await?;

  let audit = AdminActionLogQuery {
    local_site_id: first.local_site.id,
    ..Default::default()
  }
  .list(pool)
  .await?;
  assert!(
    audit
      .items
      .iter()
      .any(|entry| entry.action == AdminActionKind::CreateScreenedIp)
  );
  assert!(
    audit
      .items
      .iter()
      .any(|entry| entry.action == AdminActionKind::UpdateScreenedIp)
  );
  assert!(
    audit
      .items
      .iter()
      .any(|entry| entry.action == AdminActionKind::DeleteScreenedIp)
  );

  Instance::delete(pool, second_instance.id).await?;
  first.delete(pool).await
}

#[actix_web::test]
#[serial]
async fn last_allow_admin_rule_cannot_be_removed() -> LemmyResult<()> {
  let base = LemmyContext::init_test_context().await;
  let pool = &mut base.pool();
  let first = TestData::create(pool).await?;
  let first_admin = create_site_user(
    pool,
    first.instance.id,
    first.local_site.id,
    "allowlist_admin",
    "allowlist-admin@example.com",
    true,
  )
  .await?;
  let conn = &mut get_conn(pool).await?;
  let rule = ScreenedIp::create_in_conn(
    conn,
    &ScreenedIpInsertForm {
      local_site_id: first.local_site.id,
      ip_address: "198.51.100.0/24".parse()?,
      action: ScreenedIpAction::AllowAdmin,
    },
  )
  .await?;
  LocalSite::update(
    pool,
    first.local_site.id,
    &lemmy_db_schema::source::local_site::LocalSiteUpdateForm {
      admin_ip_allowlist_enabled: Some(true),
      ..Default::default()
    },
  )
  .await?;

  let (context, tenant) = site_context(&base, first.local_site.id).await?;
  let web_context = actix_web::web::Data::new(context.app_data().clone());
  let delete_result = delete_screened_ip(
    Path::from(rule.id),
    TestRequest::default().to_http_request(),
    web_context.clone(),
    first_admin.clone(),
    tenant.clone(),
  )
  .await;
  assert!(
    delete_result
      .is_err_and(|error| error.error_type == LemmyErrorType::ScreenedIpLastAllowAdminRule)
  );

  let edit_result = edit_screened_ip(
    Path::from(rule.id),
    Json(EditScreenedIp {
      action: Some(ScreenedIpAction::Block),
      ..Default::default()
    }),
    TestRequest::default().to_http_request(),
    web_context,
    first_admin,
    tenant,
  )
  .await;
  assert!(
    edit_result
      .is_err_and(|error| error.error_type == LemmyErrorType::ScreenedIpLastAllowAdminRule)
  );

  first.delete(pool).await
}

#[actix_web::test]
#[serial]
async fn blocked_login_and_admin_allowlist_are_enforced() -> LemmyResult<()> {
  let base = LemmyContext::init_test_context().await;
  let pool = &mut base.pool();
  let first = TestData::create(pool).await?;
  let user_person = Person::create(
    pool,
    &PersonInsertForm::test_form(first.instance.id, "login_user"),
  )
  .await?;
  let user = LocalUser::create(
    pool,
    &LocalUserInsertForm {
      local_site_id: first.local_site.id,
      email: Some("login-user@example.com".into()),
      email_verified: Some(true),
      accepted_application: Some(true),
      ..LocalUserInsertForm::new(user_person.id, first.local_site.id, Some("password".into()))
    },
    vec![],
  )
  .await?;
  let admin_person = Person::create(
    pool,
    &PersonInsertForm::test_form(first.instance.id, "allowlist_user"),
  )
  .await?;
  let admin = LocalUser::create(
    pool,
    &LocalUserInsertForm {
      local_site_id: first.local_site.id,
      email: Some("allowlist-user@example.com".into()),
      email_verified: Some(true),
      accepted_application: Some(true),
      admin: Some(true),
      ..LocalUserInsertForm::new(admin_person.id, first.local_site.id, Some("password".into()))
    },
    vec![],
  )
  .await?;

  let conn = &mut get_conn(pool).await?;
  ScreenedIp::create_in_conn(
    conn,
    &ScreenedIpInsertForm {
      local_site_id: first.local_site.id,
      ip_address: "203.0.113.30/32".parse()?,
      action: ScreenedIpAction::Block,
    },
  )
  .await?;
  ScreenedIp::create_in_conn(
    conn,
    &ScreenedIpInsertForm {
      local_site_id: first.local_site.id,
      ip_address: "198.51.100.0/24".parse()?,
      action: ScreenedIpAction::AllowAdmin,
    },
  )
  .await?;

  LocalSite::update(
    pool,
    first.local_site.id,
    &lemmy_db_schema::source::local_site::LocalSiteUpdateForm {
      admin_ip_allowlist_enabled: Some(true),
      ..Default::default()
    },
  )
  .await?;

  let (context, tenant) = site_context(&base, first.local_site.id).await?;
  let web_context = actix_web::web::Data::new(context.app_data().clone());
  let login_payload = |name: &str| {
    Json(Login {
      username_or_email: name.to_string().into(),
      password: "password".to_string().into(),
      totp_2fa_token: None,
      stay_logged_in: None,
    })
  };

  let blocked = login(
    login_payload("login_user"),
    TestRequest::default()
      .peer_addr("203.0.113.30:443".parse().unwrap())
      .to_http_request(),
    web_context.clone(),
    tenant.clone(),
  )
  .await;
  assert!(blocked.is_err_and(|error| error.error_type == LemmyErrorType::IpBlocked));
  assert!(LoginToken::list_recent(pool, user.id, 10).await?.is_empty());

  let blocked_registration = register(
    Json(Register {
      username: "blocked_reg".into(),
      password: "password123".to_string().into(),
      password_verify: "password123".to_string().into(),
      email: Some("blocked-reg@example.com".to_string().into()),
      show_nsfw: None,
      captcha_uuid: None,
      captcha_answer: None,
      honeypot: None,
      answer: None,
      stay_logged_in: None,
      token: None,
    }),
    TestRequest::default()
      .peer_addr("203.0.113.30:443".parse().unwrap())
      .to_http_request(),
    context.clone(),
    tenant.clone(),
  )
  .await;
  assert!(
    blocked_registration.is_err_and(|error| error.error_type == LemmyErrorType::IpBlocked)
  );
  assert!(
    Person::read_from_name(pool, "blocked_reg", None, Some(first.local_site.id), true)
      .await?
      .is_none()
  );

  let blocked_oauth = authenticate_with_oauth(
    Json(AuthenticateWithOauth {
      code: "blocked".into(),
      oauth_provider_id: OAuthProviderId(1),
      redirect_uri: "http://example.com/oauth/callback".parse()?,
      show_nsfw: None,
      username: None,
      answer: None,
      pkce_code_verifier: None,
      totp_2fa_token: None,
      stay_logged_in: None,
    }),
    TestRequest::default()
      .peer_addr("203.0.113.30:443".parse().unwrap())
      .to_http_request(),
    context.clone(),
    tenant.clone(),
  )
  .await;
  assert!(blocked_oauth.is_err_and(|error| error.error_type == LemmyErrorType::IpBlocked));

  let denied = login(
    login_payload("allowlist_user"),
    TestRequest::default()
      .peer_addr("203.0.113.40:443".parse().unwrap())
      .to_http_request(),
    web_context.clone(),
    tenant.clone(),
  )
  .await;
  assert!(denied.is_err_and(|error| error.error_type == LemmyErrorType::IpBlocked));

  let allowed = login(
    login_payload("allowlist_user"),
    TestRequest::default()
      .peer_addr("198.51.100.5:443".parse().unwrap())
      .to_http_request(),
    web_context.clone(),
    tenant.clone(),
  )
  .await?;
  assert!(allowed.0.jwt.is_some());

  let normal = login(
    login_payload("login_user"),
    TestRequest::default()
      .peer_addr("203.0.113.40:443".parse().unwrap())
      .to_http_request(),
    web_context,
    tenant,
  )
  .await?;
  assert!(normal.0.jwt.is_some());
  assert!(!LoginToken::list_recent(pool, user.id, 10).await?.is_empty());
  let history = UserIpHistory::list_for_user(pool, user.id).await?;
  assert!(
    history
      .iter()
      .any(|row| row.ip_address == "203.0.113.40/32".parse::<IpNet>().unwrap())
  );
  let _ = admin;

  first.delete(pool).await
}
