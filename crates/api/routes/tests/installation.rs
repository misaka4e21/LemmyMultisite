#![expect(clippy::unwrap_used, clippy::indexing_slicing)]

use actix_web::cookie_0_18::{Cookie, SameSite, time::Duration as CookieDuration};
use actix_web::http::StatusCode;
use actix_web::web::{Data, Json, Path, Query};
use actix_web::{App, HttpResponse, test};
use chrono::{Duration, Utc};
use lemmy_api_routes::installation::*;
use lemmy_api_utils::{
  context::LemmyContext,
  installation_admin::{
    INSTALLATION_ADMIN_COOKIE_NAME, INSTALLATION_ADMIN_COOKIE_PATH,
    INSTALLATION_ADMIN_SESSION_DAYS, InstallationAdminAuth, InstallationAdminClaims,
    installation_admin_cookie,
  },
  tenant::TenantContext,
};
use lemmy_db_schema::source::{
  installation_admin::InstallationAdmin,
  installation_admin_session::{InstallationAdminSession, InstallationAdminSessionInsertForm},
  installation_setting::{InstallationSetting, SETTING_SMTP_CONNECTION},
  media::{MediaDeletionQueueRow, MediaObject, MediaObjectInsertForm},
};
use lemmy_db_views_site::SiteView;
use lemmy_db_views_site::installation::*;
use lemmy_diesel_utils::sensitive::SensitiveString;
use lemmy_routes::middleware::tenant::TenantMiddleware;
use lemmy_utils::error::LemmyResult;
use lemmy_utils::rate_limit::RateLimit;
use serial_test::serial;
use uuid::Uuid;

fn response_cookie(response: &HttpResponse, name: &str) -> Option<Cookie<'static>> {
  response
    .cookies_0_18()
    .find(|cookie| cookie.name() == name)
    .map(|cookie| cookie.into_owned())
}

async fn setup() -> LemmyResult<(
  Data<LemmyContext>,
  InstallationAdmin,
  InstallationAdminAuth,
  String,
)> {
  let context = LemmyContext::init_test_context().await;
  let context = Data::new(context.app_data().clone());
  let suffix = Uuid::new_v4().simple().to_string();
  let username = format!("install_admin_{suffix}");
  let admin = InstallationAdmin::create(&mut context.pool(), &username, "valid-password").await?;
  let jti = Uuid::new_v4().to_string();
  InstallationAdminSession::create(
    &mut context.pool(),
    &InstallationAdminSessionInsertForm {
      admin_id: admin.id,
      jti: jti.clone(),
      expires_at: Utc::now() + Duration::hours(1),
      ip: None,
      user_agent: None,
    },
  )
  .await?;
  let auth = InstallationAdminAuth {
    id: admin.id,
    username: admin.username.clone(),
    jti,
  };
  Ok((context, admin, auth, suffix))
}

#[tokio::test]
async fn installation_site_email_update_deserialization() {
  let omitted: InstallationSiteEmailUpdate = serde_json::from_value(serde_json::json!({})).unwrap();
  assert!(omitted.smtp_connection.is_none());
  assert!(omitted.smtp_from_address.is_none());

  let values: InstallationSiteEmailUpdate = serde_json::from_value(serde_json::json!({
    "smtp_connection": "smtps://user:secret@mail.example:465",
    "smtp_from_address": "noreply@mail.example"
  }))
  .unwrap();
  assert_eq!(
    values
      .smtp_connection
      .as_ref()
      .and_then(|value| value.as_deref()),
    Some("smtps://user:secret@mail.example:465")
  );
  assert_eq!(
    values
      .smtp_from_address
      .as_ref()
      .and_then(|value| value.as_deref()),
    Some("noreply@mail.example")
  );

  let cleared: InstallationSiteEmailUpdate = serde_json::from_value(serde_json::json!({
    "smtp_connection": null,
    "smtp_from_address": null
  }))
  .unwrap();
  assert!(matches!(cleared.smtp_connection, Some(None)));
  assert!(matches!(cleared.smtp_from_address, Some(None)));
}

#[tokio::test]
#[serial]
async fn installation_admin_accounts_and_sessions() -> LemmyResult<()> {
  let (context, admin, auth, _suffix) = setup().await?;

  let me = installation_me(auth.clone(), context.clone()).await?.0;
  assert_eq!(me.id, admin.id);

  let second_name = format!("install_second_{}", Uuid::new_v4().simple());
  let created = installation_create_admin(
    Json(InstallationAdminCreate {
      username: second_name.clone(),
      password: SensitiveString::from("second-valid-password"),
    }),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0;
  assert_eq!(created.username, second_name);
  let listed = installation_list_admins(auth.clone(), context.clone())
    .await?
    .0;
  assert!(listed.iter().any(|item| item.id == created.id));

  installation_delete_admin(Path::from(created.id), auth.clone(), context.clone()).await?;
  assert!(
    installation_delete_admin(Path::from(admin.id), auth.clone(), context.clone())
      .await
      .is_err()
  );

  let logout_token = InstallationAdminClaims::generate(admin.id, auth.jti.clone(), &context)?;
  let logout_response = installation_logout(
    test::TestRequest::default()
      .cookie_0_18(installation_admin_cookie(&logout_token, false))
      .to_http_request(),
    context.clone(),
  )
  .await?;
  assert_eq!(logout_response.status(), StatusCode::OK);
  let removal = response_cookie(&logout_response, INSTALLATION_ADMIN_COOKIE_NAME)
    .ok_or(lemmy_utils::error::LemmyErrorType::NotLoggedIn)?;
  assert_eq!(removal.path(), Some(INSTALLATION_ADMIN_COOKIE_PATH));
  assert_eq!(removal.max_age(), Some(CookieDuration::ZERO));
  assert!(
    InstallationAdminSession::read_active(&mut context.pool(), &auth.jti)
      .await?
      .is_none()
  );

  let jti = Uuid::new_v4().to_string();
  InstallationAdminSession::create(
    &mut context.pool(),
    &InstallationAdminSessionInsertForm {
      admin_id: admin.id,
      jti: jti.clone(),
      expires_at: Utc::now() + Duration::hours(1),
      ip: None,
      user_agent: None,
    },
  )
  .await?;
  let auth = InstallationAdminAuth {
    id: admin.id,
    username: admin.username.clone(),
    jti: jti.clone(),
  };

  assert!(
    installation_change_password(
      Json(InstallationAdminPasswordChange {
        current_password: SensitiveString::from("wrong-password"),
        new_password: SensitiveString::from("new-valid-password"),
        new_password_verify: SensitiveString::from("new-valid-password"),
      }),
      auth.clone(),
      context.clone(),
    )
    .await
    .is_err()
  );
  assert!(
    installation_change_password(
      Json(InstallationAdminPasswordChange {
        current_password: SensitiveString::from("valid-password"),
        new_password: SensitiveString::from("short"),
        new_password_verify: SensitiveString::from("short"),
      }),
      auth.clone(),
      context.clone(),
    )
    .await
    .is_err()
  );
  let password_response = installation_change_password(
    Json(InstallationAdminPasswordChange {
      current_password: SensitiveString::from("valid-password"),
      new_password: SensitiveString::from("new-valid-password"),
      new_password_verify: SensitiveString::from("new-valid-password"),
    }),
    auth.clone(),
    context.clone(),
  )
  .await?;
  assert_eq!(password_response.status(), StatusCode::OK);
  let removal = response_cookie(&password_response, INSTALLATION_ADMIN_COOKIE_NAME)
    .ok_or(lemmy_utils::error::LemmyErrorType::NotLoggedIn)?;
  assert_eq!(removal.path(), Some(INSTALLATION_ADMIN_COOKIE_PATH));
  assert_eq!(removal.max_age(), Some(CookieDuration::ZERO));
  assert!(
    InstallationAdminSession::read_active(&mut context.pool(), &jti)
      .await?
      .is_none()
  );

  let audit = installation_list_audit(
    Query(InstallationAuditLogParams::default()),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0;
  assert!(
    audit
      .items
      .iter()
      .any(|entry| entry.action == "admin.password_change")
  );

  InstallationAdmin::delete(&mut context.pool(), admin.id).await?;
  Ok(())
}

#[tokio::test]
#[serial]
async fn installation_sites_settings_and_denylist() -> LemmyResult<()> {
  let (context, admin, auth, suffix) = setup().await?;
  let hostname = format!("site-{suffix}.example");
  let created = installation_create_site(
    Json(InstallationCreateSite {
      hostname: hostname.clone(),
      site_name: "Site Test".to_string(),
      admin_username: "site_admin".to_string(),
      admin_password: SensitiveString::from("site-valid-password"),
      admin_email: None,
      smtp_connection: Some(SensitiveString::from(
        "smtps://user:secret@mail.example:465",
      )),
      smtp_from_address: Some("noreply@mail.example".to_string()),
    }),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0;
  assert_eq!(created.hostname, hostname);
  assert_eq!(created.status, InstallationSiteStatus::Active);
  assert!(created.smtp_configured);
  let serialized = serde_json::to_string(&created).unwrap();
  assert!(!serialized.contains("smtp_connection"));
  assert!(!serialized.contains("user:secret"));
  let site_id = created.id.0;
  let public_site_view =
    lemmy_db_views_site::SiteView::read_by_id(&mut context.pool(), created.id).await?;
  let public_serialized = serde_json::to_string(&public_site_view).unwrap();
  assert!(!public_serialized.contains("smtp_connection"));
  assert!(!public_serialized.contains("user:secret"));

  let listed = installation_list_sites(auth.clone(), context.clone())
    .await?
    .0;
  assert!(listed.iter().any(|site| site.id == created.id));
  let detail = installation_get_site(Path::from(site_id), auth.clone(), context.clone())
    .await?
    .0;
  assert_eq!(detail.hostname, hostname);

  let settings = installation_get_settings(auth.clone(), context.clone())
    .await?
    .0;
  assert!(
    settings
      .site_email_overrides
      .iter()
      .any(|site| site.hostname == hostname && site.smtp_connection_configured)
  );
  let updated = installation_update_email_settings(
    Json(InstallationEmailSettingsUpdate {
      smtp_connection: Some(Some(SensitiveString::from(
        "smtps://install:secret@mail.example:465",
      ))),
      smtp_from_address: Some(Some("noreply@install.example".to_string())),
    }),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0;
  assert!(updated.email.smtp_connection_configured);
  assert_eq!(
    updated.email.smtp_connection_source,
    InstallationSettingSource::Database
  );
  let serialized = serde_json::to_string(&updated).unwrap();
  assert!(!serialized.contains("install:secret"));
  let audit_before_noop = installation_list_audit(
    Query(InstallationAuditLogParams::default()),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0
  .items
  .iter()
  .filter(|entry| entry.action == "settings.email_update")
  .count();
  installation_update_email_settings(
    Json(InstallationEmailSettingsUpdate {
      smtp_connection: Some(Some(SensitiveString::from(
        "smtps://install:secret@mail.example:465",
      ))),
      smtp_from_address: Some(Some("noreply@install.example".to_string())),
    }),
    auth.clone(),
    context.clone(),
  )
  .await?;
  let audit_after_noop = installation_list_audit(
    Query(InstallationAuditLogParams::default()),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0
  .items
  .iter()
  .filter(|entry| entry.action == "settings.email_update")
  .count();
  assert_eq!(audit_before_noop, audit_after_noop);
  assert!(
    installation_update_email_settings(
      Json(InstallationEmailSettingsUpdate {
        smtp_connection: Some(Some(SensitiveString::from("not-a-url"))),
        smtp_from_address: None,
      }),
      auth.clone(),
      context.clone(),
    )
    .await
    .is_err()
  );
  let cleared = installation_update_email_settings(
    Json(InstallationEmailSettingsUpdate {
      smtp_connection: Some(None),
      smtp_from_address: Some(None),
    }),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0;
  assert!(!cleared.email.smtp_connection_configured);
  assert!(
    InstallationSetting::get_value(&mut context.pool(), SETTING_SMTP_CONNECTION)
      .await?
      .is_none()
  );

  let evil_domain = format!("evil-{suffix}.example");
  assert!(
    installation_create_denylist(
      Json(InstallationDenylistCreate {
        domain: hostname.clone(),
        reason: "local site".to_string(),
        expires_at: None,
      }),
      auth.clone(),
      context.clone(),
    )
    .await
    .is_err()
  );
  let denial = installation_create_denylist(
    Json(InstallationDenylistCreate {
      domain: evil_domain.clone(),
      reason: "spam".to_string(),
      expires_at: None,
    }),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0;
  assert_eq!(denial.domain, evil_domain);
  let denylist = installation_list_denylist(auth.clone(), context.clone())
    .await?
    .0;
  assert!(denylist.iter().any(|entry| entry.id == denial.id));
  installation_delete_denylist(Path::from(denial.id), auth.clone(), context.clone()).await?;

  let disabled = installation_disable_site(Path::from(site_id), auth.clone(), context.clone())
    .await?
    .0;
  assert_eq!(disabled.status, InstallationSiteStatus::Disabled);
  let disabled_again =
    installation_disable_site(Path::from(site_id), auth.clone(), context.clone())
      .await?
      .0;
  assert_eq!(disabled_again.status, InstallationSiteStatus::Disabled);
  let enabled = installation_enable_site(Path::from(site_id), auth.clone(), context.clone())
    .await?
    .0;
  assert_eq!(enabled.status, InstallationSiteStatus::Active);

  installation_remove_site(Path::from(site_id), auth.clone(), context.clone()).await?;
  assert!(
    installation_get_site(Path::from(site_id), auth.clone(), context.clone())
      .await
      .is_err()
  );
  let removed = installation_list_removed_sites(auth.clone(), context.clone())
    .await?
    .0;
  assert!(removed.iter().any(|site| site.hostname == hostname));
  assert!(
    installation_create_site(
      Json(InstallationCreateSite {
        hostname: hostname.clone(),
        site_name: "Reused".to_string(),
        admin_username: "reused_admin".to_string(),
        admin_password: SensitiveString::from("site-valid-password"),
        admin_email: None,
        smtp_connection: None,
        smtp_from_address: None,
      }),
      auth.clone(),
      context.clone(),
    )
    .await
    .is_err()
  );

  let audit = installation_list_audit(
    Query(InstallationAuditLogParams::default()),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0;
  assert!(
    audit
      .items
      .iter()
      .any(|entry| entry.action == "site.create")
  );
  assert!(
    audit
      .items
      .iter()
      .any(|entry| entry.action == "settings.email_update")
  );
  assert!(
    audit
      .items
      .iter()
      .any(|entry| entry.action == "denylist.create")
  );
  let serialized = serde_json::to_string(&audit).unwrap();
  assert!(!serialized.contains("user:secret"));
  assert!(!serialized.contains("install:secret"));

  InstallationAdmin::delete(&mut context.pool(), admin.id).await?;
  Ok(())
}

#[tokio::test]
#[serial]
async fn installation_site_smtp_overrides() -> LemmyResult<()> {
  let (context, admin, auth, suffix) = setup().await?;

  let invalid_connection_hostname = format!("invalid-smtp-{suffix}.example");
  assert!(
    installation_create_site(
      Json(InstallationCreateSite {
        hostname: invalid_connection_hostname.clone(),
        site_name: "Invalid SMTP".to_string(),
        admin_username: "invalid_smtp_admin".to_string(),
        admin_password: SensitiveString::from("site-valid-password"),
        admin_email: None,
        smtp_connection: Some(SensitiveString::from("not-a-url")),
        smtp_from_address: None,
      }),
      auth.clone(),
      context.clone(),
    )
    .await
    .is_err()
  );

  let invalid_sender_hostname = format!("invalid-sender-{suffix}.example");
  assert!(
    installation_create_site(
      Json(InstallationCreateSite {
        hostname: invalid_sender_hostname.clone(),
        site_name: "Invalid Sender".to_string(),
        admin_username: "invalid_sender_admin".to_string(),
        admin_password: SensitiveString::from("site-valid-password"),
        admin_email: None,
        smtp_connection: None,
        smtp_from_address: Some("not-an-email".to_string()),
      }),
      auth.clone(),
      context.clone(),
    )
    .await
    .is_err()
  );
  let listed = installation_list_sites(auth.clone(), context.clone())
    .await?
    .0;
  assert!(!listed.iter().any(|site| {
    site.hostname == invalid_connection_hostname || site.hostname == invalid_sender_hostname
  }));

  let hostname = format!("smtp-{suffix}.example");
  let created = installation_create_site(
    Json(InstallationCreateSite {
      hostname: hostname.clone(),
      site_name: "SMTP Site".to_string(),
      admin_username: "smtp_admin".to_string(),
      admin_password: SensitiveString::from("site-valid-password"),
      admin_email: None,
      smtp_connection: None,
      smtp_from_address: None,
    }),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0;
  assert!(!created.smtp_configured);
  let site_id = created.id.0;
  let target_id = site_id.to_string();

  let other_hostname = format!("smtp-other-{suffix}.example");
  let other = installation_create_site(
    Json(InstallationCreateSite {
      hostname: other_hostname,
      site_name: "Other SMTP Site".to_string(),
      admin_username: "other_smtp_admin".to_string(),
      admin_password: SensitiveString::from("site-valid-password"),
      admin_email: None,
      smtp_connection: Some(SensitiveString::from(
        "smtps://other:secret@mail.example:465",
      )),
      smtp_from_address: Some("noreply@other.example".to_string()),
    }),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0;
  let other_site_id = other.id.0;

  let cached_tenant = TenantContext::read_by_hostname(&mut context.pool(), &hostname).await?;
  assert!(cached_tenant.local_site().smtp_connection.is_none());
  let cached_site = SiteView::read_by_id(&mut context.pool(), created.id).await?;
  assert!(cached_site.local_site.smtp_connection.is_none());

  let set_connection = "smtps://site:secret@mail.example:465";
  let set_sender = "noreply@site.example";
  let updated = installation_update_site_email(
    Path::from(site_id),
    Json(InstallationSiteEmailUpdate {
      smtp_connection: Some(Some(SensitiveString::from(set_connection))),
      smtp_from_address: Some(Some(set_sender.to_string())),
    }),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0;
  assert!(updated.smtp_configured);
  assert_eq!(updated.smtp_from_address.as_deref(), Some(set_sender));
  let serialized = serde_json::to_string(&updated).unwrap();
  assert!(!serialized.contains("smtp_connection"));
  assert!(!serialized.contains("site:secret"));

  let detail = installation_get_site(Path::from(site_id), auth.clone(), context.clone())
    .await?
    .0;
  assert_eq!(detail.smtp_from_address.as_deref(), Some(set_sender));
  let tenant = TenantContext::read_by_hostname(&mut context.pool(), &hostname).await?;
  assert_eq!(
    tenant.local_site().smtp_connection.as_deref(),
    Some(set_connection)
  );
  let stored = SiteView::read_by_id(&mut context.pool(), created.id).await?;
  assert_eq!(
    stored.local_site.smtp_connection.as_deref(),
    Some(set_connection)
  );

  let other_stored = SiteView::read_by_id(&mut context.pool(), other.id).await?;
  assert_eq!(
    other_stored.local_site.smtp_connection.as_deref(),
    Some("smtps://other:secret@mail.example:465")
  );
  assert_eq!(
    other_stored.local_site.smtp_from_address.as_deref(),
    Some("noreply@other.example")
  );

  let audit = installation_list_audit(
    Query(InstallationAuditLogParams::default()),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0;
  let update_audit = audit
    .items
    .iter()
    .find(|entry| {
      entry.action == "site.email_update" && entry.target_id.as_deref() == Some(target_id.as_str())
    })
    .ok_or(lemmy_utils::error::LemmyErrorType::NotFound)?;
  assert_eq!(update_audit.details["smtp_connection_changed"], true);
  assert_eq!(update_audit.details["smtp_from_address_changed"], true);
  let audit_serialized = serde_json::to_string(&audit).unwrap();
  assert!(!audit_serialized.contains("site:secret"));

  let before_noop = installation_list_audit(
    Query(InstallationAuditLogParams::default()),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0
  .items
  .iter()
  .filter(|entry| {
    entry.action == "site.email_update" && entry.target_id.as_deref() == Some(target_id.as_str())
  })
  .count();
  installation_update_site_email(
    Path::from(site_id),
    Json(InstallationSiteEmailUpdate {
      smtp_connection: Some(Some(SensitiveString::from(set_connection))),
      smtp_from_address: Some(Some(set_sender.to_string())),
    }),
    auth.clone(),
    context.clone(),
  )
  .await?;
  let after_noop = installation_list_audit(
    Query(InstallationAuditLogParams::default()),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0
  .items
  .iter()
  .filter(|entry| {
    entry.action == "site.email_update" && entry.target_id.as_deref() == Some(target_id.as_str())
  })
  .count();
  assert_eq!(before_noop, after_noop);

  assert!(
    installation_update_site_email(
      Path::from(site_id),
      Json(InstallationSiteEmailUpdate {
        smtp_connection: Some(Some(SensitiveString::from("not-a-url"))),
        smtp_from_address: None,
      }),
      auth.clone(),
      context.clone(),
    )
    .await
    .is_err()
  );
  assert!(
    installation_update_site_email(
      Path::from(site_id),
      Json(InstallationSiteEmailUpdate {
        smtp_connection: None,
        smtp_from_address: Some(Some("not-an-email".to_string())),
      }),
      auth.clone(),
      context.clone(),
    )
    .await
    .is_err()
  );
  let stored_after_invalid = SiteView::read_by_id(&mut context.pool(), created.id).await?;
  assert_eq!(
    stored_after_invalid.local_site.smtp_connection.as_deref(),
    Some(set_connection)
  );
  assert_eq!(
    stored_after_invalid.local_site.smtp_from_address.as_deref(),
    Some(set_sender)
  );

  let partial_sender = "noreply@updated.example";
  let partial = installation_update_site_email(
    Path::from(site_id),
    Json(InstallationSiteEmailUpdate {
      smtp_connection: None,
      smtp_from_address: Some(Some(partial_sender.to_string())),
    }),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0;
  assert_eq!(partial.smtp_from_address.as_deref(), Some(partial_sender));
  let stored = SiteView::read_by_id(&mut context.pool(), created.id).await?;
  assert_eq!(
    stored.local_site.smtp_connection.as_deref(),
    Some(set_connection)
  );
  let partial_audit = installation_list_audit(
    Query(InstallationAuditLogParams::default()),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0;
  assert!(partial_audit.items.iter().any(|entry| {
    entry.action == "site.email_update"
      && entry.target_id.as_deref() == Some(target_id.as_str())
      && entry.details["smtp_connection_changed"] == false
      && entry.details["smtp_from_address_changed"] == true
  }));

  let cleared_connection = installation_update_site_email(
    Path::from(site_id),
    Json(InstallationSiteEmailUpdate {
      smtp_connection: Some(None),
      smtp_from_address: None,
    }),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0;
  assert!(!cleared_connection.smtp_configured);
  assert_eq!(
    cleared_connection.smtp_from_address.as_deref(),
    Some(partial_sender)
  );
  let stored = SiteView::read_by_id(&mut context.pool(), created.id).await?;
  assert!(stored.local_site.smtp_connection.is_none());

  let cleared_sender = installation_update_site_email(
    Path::from(site_id),
    Json(InstallationSiteEmailUpdate {
      smtp_connection: None,
      smtp_from_address: Some(None),
    }),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0;
  assert!(cleared_sender.smtp_from_address.is_none());

  let disabled = installation_disable_site(Path::from(site_id), auth.clone(), context.clone())
    .await?
    .0;
  assert_eq!(disabled.status, InstallationSiteStatus::Disabled);
  let disabled_update = installation_update_site_email(
    Path::from(site_id),
    Json(InstallationSiteEmailUpdate {
      smtp_connection: Some(Some(SensitiveString::from(
        "smtps://disabled:secret@mail.example:465",
      ))),
      smtp_from_address: Some(Some("noreply@disabled.example".to_string())),
    }),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0;
  assert_eq!(disabled_update.status, InstallationSiteStatus::Disabled);
  assert!(disabled_update.smtp_configured);
  assert_eq!(
    disabled_update.smtp_from_address.as_deref(),
    Some("noreply@disabled.example")
  );

  assert!(
    installation_update_site_email(
      Path::from(i32::MAX),
      Json(InstallationSiteEmailUpdate::default()),
      auth.clone(),
      context.clone(),
    )
    .await
    .is_err()
  );

  installation_remove_site(Path::from(site_id), auth.clone(), context.clone()).await?;
  installation_remove_site(Path::from(other_site_id), auth.clone(), context.clone()).await?;
  InstallationAdmin::delete(&mut context.pool(), admin.id).await?;
  Ok(())
}

#[tokio::test]
#[serial]
async fn installation_media_queue_lists_and_retries() -> LemmyResult<()> {
  let (context, admin, auth, suffix) = setup().await?;
  let form = MediaObjectInsertForm {
    content_hash: format!("queue-content-{suffix}"),
    canonical_pictrs_alias: format!("queue_alias_{suffix}"),
    size_bytes: 12,
    width: 2,
    height: 3,
    content_type: "image/png".to_string(),
    blurhash: None,
  };
  let (media, _) = MediaObject::create_or_read(&mut context.pool(), &form).await?;
  MediaDeletionQueueRow::enqueue(&mut context.pool(), media.id).await?;

  let too_many = (0..101)
    .map(|offset| media.id + i64::from(offset))
    .collect();
  let error = installation_retry_media_deletion_queue(
    Json(InstallationMediaRetryRequest {
      media_ids: Some(too_many),
    }),
    auth.clone(),
    context.clone(),
  )
  .await
  .err()
  .expect("oversized retry batch must fail");
  assert_eq!(error.error_type, lemmy_utils::error::LemmyErrorType::InvalidBodyField);

  let list = installation_list_media_deletion_queue(
    Query(InstallationMediaDeletionParams::default()),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0;
  assert!(
    list
      .items
      .iter()
      .any(|entry| entry.media_id == media.id && entry.attempts == 0)
  );

  let retry = installation_retry_media_deletion_queue(
    Json(InstallationMediaRetryRequest {
      media_ids: Some(vec![media.id]),
    }),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0;
  assert_eq!(retry.attempted, 1);
  assert_eq!(retry.deleted + retry.failed, 1);
  if retry.failed == 1 {
    let queue_row = MediaDeletionQueueRow::read(&mut context.pool(), media.id)
      .await?
      .ok_or(lemmy_utils::error::LemmyErrorType::NotFound)?;
    assert_eq!(queue_row.attempts, 1);
    assert!(queue_row.last_error.is_some());
  }

  let audit = installation_list_audit(
    Query(InstallationAuditLogParams::default()),
    auth.clone(),
    context.clone(),
  )
  .await?
  .0;
  assert!(
    audit
      .items
      .iter()
      .any(|entry| entry.action == "media.retry")
  );

  if MediaObject::read(&mut context.pool(), media.id)
    .await?
    .is_some()
  {
    MediaDeletionQueueRow::enqueue(&mut context.pool(), media.id).await?;
    MediaObject::delete_queued_by_alias(&mut context.pool(), &media.canonical_pictrs_alias).await?;
  }
  InstallationAdmin::delete(&mut context.pool(), admin.id).await?;
  Ok(())
}

#[tokio::test]
#[serial]
async fn documented_http_routes_work_without_site_host() -> LemmyResult<()> {
  let context = LemmyContext::init_test_context().await;
  let base_context = context.app_data().clone();
  let context = Data::new(base_context.clone());
  let suffix = Uuid::new_v4().simple().to_string();
  let username = format!("http_admin_{suffix}");
  let admin = InstallationAdmin::create(&mut context.pool(), &username, "valid-password").await?;
  let rate_limit = RateLimit::new(RateLimit::default_config());
  let app = test::init_service(
    App::new()
      .app_data(context.clone())
      .wrap(TenantMiddleware::new(base_context))
      .configure(|cfg| lemmy_api_routes::config(cfg, &rate_limit)),
  )
  .await;

  let unknown_login = test::call_service(
    &app,
    test::TestRequest::post()
      .uri("/api/v4/installation/login")
      .set_json(serde_json::json!({
        "username": format!("missing_{suffix}"),
        "password": "valid-password"
      }))
      .to_request(),
  )
  .await;
  let unknown_status = unknown_login.status();
  let unknown_body: serde_json::Value = test::read_body_json(unknown_login).await;
  let wrong_login = test::call_service(
    &app,
    test::TestRequest::post()
      .uri("/api/v4/installation/login")
      .set_json(serde_json::json!({
        "username": username,
        "password": "wrong-password"
      }))
      .to_request(),
  )
  .await;
  let wrong_status = wrong_login.status();
  let wrong_body: serde_json::Value = test::read_body_json(wrong_login).await;
  assert!(!unknown_status.is_success());
  assert_eq!(unknown_status, wrong_status);
  assert_eq!(unknown_body, wrong_body);

  let login_response = test::call_service(
    &app,
    test::TestRequest::post()
      .uri("/api/v4/installation/login")
      .set_json(serde_json::json!({
        "username": username,
        "password": "valid-password"
      }))
      .to_request(),
  )
  .await;
  assert!(login_response.status().is_success());
  let login_cookie = response_cookie(login_response.response(), INSTALLATION_ADMIN_COOKIE_NAME)
    .ok_or(lemmy_utils::error::LemmyErrorType::NotLoggedIn)?;
  assert_eq!(login_cookie.path(), Some(INSTALLATION_ADMIN_COOKIE_PATH));
  assert_eq!(login_cookie.http_only(), Some(true));
  assert_eq!(login_cookie.same_site(), Some(SameSite::Lax));
  assert_eq!(login_cookie.secure(), Some(context.settings().tls_enabled));
  assert_eq!(
    login_cookie.max_age(),
    Some(CookieDuration::days(INSTALLATION_ADMIN_SESSION_DAYS))
  );
  let login_body: serde_json::Value = test::read_body_json(login_response).await;
  assert!(login_body.get("jwt").is_none());

  let unauthorized = test::call_service(
    &app,
    test::TestRequest::get()
      .uri("/api/v4/installation/sites")
      .to_request(),
  )
  .await;
  assert_eq!(
    unauthorized.status(),
    actix_web::http::StatusCode::UNAUTHORIZED
  );

  let list_response = test::call_service(
    &app,
    test::TestRequest::get()
      .uri("/api/v4/installation/sites")
      .cookie_0_18(login_cookie.clone())
      .to_request(),
  )
  .await;
  assert!(list_response.status().is_success());

  let hostname = format!("http-{suffix}.example");
  let create_response = test::call_service(
    &app,
    test::TestRequest::post()
      .uri("/api/v4/installation/sites")
      .cookie_0_18(login_cookie.clone())
      .set_json(serde_json::json!({
        "hostname": hostname,
        "site_name": "HTTP Site",
        "admin_username": "site_admin",
        "admin_password": "site-valid-password"
      }))
      .to_request(),
  )
  .await;
  assert!(create_response.status().is_success());
  let created: serde_json::Value = test::read_body_json(create_response).await;
  assert_eq!(created["hostname"], hostname);
  let site_id = created["id"]
    .as_i64()
    .ok_or(lemmy_utils::error::LemmyErrorType::NotFound)?;

  let email_uri = format!("/api/v4/installation/sites/{site_id}/email");
  let unauthorized_email = test::call_service(
    &app,
    test::TestRequest::put()
      .uri(&email_uri)
      .set_json(serde_json::json!({
        "smtp_from_address": "noreply@http.example"
      }))
      .to_request(),
  )
  .await;
  assert_eq!(
    unauthorized_email.status(),
    actix_web::http::StatusCode::UNAUTHORIZED
  );

  let updated_email_response = test::call_service(
    &app,
    test::TestRequest::put()
      .uri(&email_uri)
      .cookie_0_18(login_cookie.clone())
      .set_json(serde_json::json!({
        "smtp_connection": "smtps://user:secret@http.example:465",
        "smtp_from_address": "noreply@http.example"
      }))
      .to_request(),
  )
  .await;
  assert!(updated_email_response.status().is_success());
  let updated_email: serde_json::Value = test::read_body_json(updated_email_response).await;
  assert_eq!(updated_email["smtp_from_address"], "noreply@http.example");
  assert!(updated_email.get("smtp_connection").is_none());
  assert!(!updated_email.to_string().contains("user:secret"));

  let installation_cookie_on_site = test::call_service(
    &app,
    test::TestRequest::get()
      .uri("/api/v4/account/validate_auth")
      .insert_header(("Host", hostname))
      .cookie_0_18(login_cookie.clone())
      .to_request(),
  )
  .await;
  assert_eq!(installation_cookie_on_site.status(), StatusCode::UNAUTHORIZED);

  let remove_uri = format!("/api/v4/installation/sites/{site_id}");
  let remove_response = test::call_service(
    &app,
    test::TestRequest::delete()
      .uri(&remove_uri)
      .cookie_0_18(login_cookie.clone())
      .to_request(),
  )
  .await;
  assert!(remove_response.status().is_success());

  let site_cookie_on_installation = test::call_service(
    &app,
    test::TestRequest::get()
      .uri("/api/v4/installation/me")
      .cookie_0_18(Cookie::new("jwt", login_cookie.value().to_string()))
      .to_request(),
  )
  .await;
  assert_eq!(site_cookie_on_installation.status(), StatusCode::UNAUTHORIZED);

  let logout_response = test::call_service(
    &app,
    test::TestRequest::post()
      .uri("/api/v4/installation/logout")
      .cookie_0_18(login_cookie.clone())
      .to_request(),
  )
  .await;
  assert_eq!(logout_response.status(), StatusCode::OK);
  let removal = response_cookie(logout_response.response(), INSTALLATION_ADMIN_COOKIE_NAME)
    .ok_or(lemmy_utils::error::LemmyErrorType::NotLoggedIn)?;
  assert_eq!(removal.max_age(), Some(CookieDuration::ZERO));

  let after_logout = test::call_service(
    &app,
    test::TestRequest::get()
      .uri("/api/v4/installation/me")
      .cookie_0_18(login_cookie.clone())
      .to_request(),
  )
  .await;
  assert_eq!(after_logout.status(), StatusCode::UNAUTHORIZED);

  let invalid_logout = test::call_service(
    &app,
    test::TestRequest::post()
      .uri("/api/v4/installation/logout")
      .to_request(),
  )
  .await;
  assert_eq!(invalid_logout.status(), StatusCode::UNAUTHORIZED);
  let removal = response_cookie(invalid_logout.response(), INSTALLATION_ADMIN_COOKIE_NAME)
    .ok_or(lemmy_utils::error::LemmyErrorType::NotLoggedIn)?;
  assert_eq!(removal.max_age(), Some(CookieDuration::ZERO));

  InstallationAdmin::delete(&mut context.pool(), admin.id).await?;
  Ok(())
}
