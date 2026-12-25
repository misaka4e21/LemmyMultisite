use actix_web::{
  HttpRequest, HttpResponse,
  web::{Data, Json, Path, Query},
};
use chrono::{Duration, Utc};
use lemmy_api_crud::site::read::invalidate_site_response;
use lemmy_api_utils::{
  context::LemmyContext,
  installation_admin::{
    INSTALLATION_ADMIN_SESSION_DAYS, InstallationAdminAuth, InstallationAdminClaims,
    installation_admin_cookie, remove_installation_admin_cookie,
  },
  request::{QueuedMediaDeletionOutcome, delete_queued_image_alias_with_outcome},
  utils::{
    check_expire_time, client_ip, local_site_rate_limit_to_rate_limit_config, password_length_check,
  },
};
use lemmy_db_schema::{
  impls::installation_audit_log::{InstallationAuditLogQuery, record_installation_admin_action},
  impls::installation_instance_denylist::normalize_denylist_domain,
  source::{
    installation_admin::InstallationAdmin,
    installation_admin_session::{InstallationAdminSession, InstallationAdminSessionInsertForm},
    installation_audit_log::InstallationAuditLog,
    installation_instance_denylist::{
      InstallationInstanceDenylist, InstallationInstanceDenylistInsertForm,
    },
    installation_setting::{
      InstallationSetting, SETTING_SMTP_CONNECTION, SETTING_SMTP_FROM_ADDRESS,
    },
    local_site::LocalSite,
    media::{MediaDeletionQueueRow, MediaObject},
  },
};
use lemmy_db_schema_file::newtypes::LocalSiteId;
use lemmy_db_views_site::{
  api::SuccessResponse,
  installation::{
    InstallationAdminCreate, InstallationAdminLogin, InstallationAdminPasswordChange,
    InstallationAdminView, InstallationAuditLogParams, InstallationChangeHostname,
    InstallationCreateSite, InstallationDenylistCreate, InstallationDenylistEntryView,
    InstallationEmailSettingsUpdate, InstallationMediaDeletionParams, InstallationMediaDeletionView,
    InstallationMediaRetryRequest, InstallationMediaRetryResponse, InstallationRemovedSiteView,
    InstallationSettingSource, InstallationSettingsView, InstallationSiteEmailOverrideView,
    InstallationSiteEmailUpdate, InstallationSiteView, InstallationStartupSettingsView,
  },
};
use lemmy_diesel_utils::pagination::PagedResponse;
use lemmy_email::installation_settings::{
  refresh_installation_email_config, validate_smtp_connection, validate_smtp_from_address,
};
use lemmy_routes::utils::{
  provision_site::{ProvisionSite, provision_site},
  site_lifecycle::{change_hostname, disable_site, enable_site, remove_site, update_site_email},
};
use lemmy_utils::error::{LemmyErrorType, LemmyResult};
use serde_json::json;
use std::collections::HashSet;
use tokio::task::spawn_blocking;
use uuid::Uuid;

const MAX_MEDIA_RETRY_BATCH: usize = 100;

async fn load_admin(
  context: &LemmyContext,
  auth: &InstallationAdminAuth,
) -> LemmyResult<InstallationAdmin> {
  InstallationAdmin::read(&mut context.pool(), auth.id).await
}

async fn invalidate_federation_config(context: &LemmyContext, local_site_id: LocalSiteId) {
  if let Some(configs) = context.federation_configs() {
    configs.invalidate(local_site_id).await;
  }
  lemmy_apub_objects::utils::functions::invalidate_local_site_data_cache(local_site_id).await;
}

async fn invalidate_all_federation_configs(context: &LemmyContext) {
  if let Some(configs) = context.federation_configs() {
    configs.invalidate_all().await;
  }
  lemmy_apub_objects::utils::functions::invalidate_all_local_site_data_cache();
}

pub async fn installation_admin_login(
  Json(data): Json<InstallationAdminLogin>,
  req: HttpRequest,
  context: Data<LemmyContext>,
) -> LemmyResult<HttpResponse> {
  let Some(admin) =
    InstallationAdmin::read_by_username(&mut context.pool(), &data.username).await?
  else {
    let password = data.password.clone();
    spawn_blocking(move || InstallationAdmin::verify_password_or_dummy(None, &password)).await?;
    return Err(LemmyErrorType::IncorrectLogin.into());
  };
  let password = data.password.clone();
  let stored_hash = admin.password_encrypted.clone();
  let valid = spawn_blocking(move || {
    InstallationAdmin::verify_password_or_dummy(Some(stored_hash.as_str()), &password)
  })
  .await?;
  if !valid {
    return Err(LemmyErrorType::IncorrectLogin.into());
  }

  let jti = Uuid::new_v4().to_string();
  let ip = client_ip(&req).map(|ip| ip.to_string());
  let user_agent = req
    .headers()
    .get(actix_web::http::header::USER_AGENT)
    .and_then(|value| value.to_str().ok())
    .map(ToString::to_string);
  InstallationAdminSession::create(
    &mut context.pool(),
    &InstallationAdminSessionInsertForm {
      admin_id: admin.id,
      jti: jti.clone(),
      expires_at: Utc::now() + Duration::days(INSTALLATION_ADMIN_SESSION_DAYS),
      ip,
      user_agent,
    },
  )
  .await?;
  let jwt = InstallationAdminClaims::generate(admin.id, jti, &context)?;
  let mut response = HttpResponse::Ok();
  response.cookie_0_18(installation_admin_cookie(
    &jwt,
    context.settings().tls_enabled,
  ));
  Ok(response.json(SuccessResponse::default()))
}

pub async fn installation_logout(
  req: HttpRequest,
  context: Data<LemmyContext>,
) -> LemmyResult<HttpResponse> {
  let secure = context.settings().tls_enabled;
  let auth = InstallationAdminAuth::authenticate(&req, context.as_ref()).await;
  let mut response = match auth {
    Ok(Some(admin)) => {
      InstallationAdminSession::revoke(&mut context.pool(), &admin.jti).await?;
      HttpResponse::Ok().json(SuccessResponse::default())
    }
    Ok(None) | Err(_) => HttpResponse::Unauthorized().json(LemmyErrorType::NotLoggedIn),
  };
  response.add_removal_cookie_0_18(&remove_installation_admin_cookie(secure))?;
  Ok(response)
}

pub async fn installation_me(
  admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<InstallationAdminView>> {
  let admin = load_admin(&context, &admin).await?;
  Ok(Json(admin.into()))
}

pub async fn installation_change_password(
  Json(data): Json<InstallationAdminPasswordChange>,
  admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<HttpResponse> {
  password_length_check(&data.new_password)?;
  if data.new_password != data.new_password_verify {
    return Err(LemmyErrorType::PasswordsDoNotMatch.into());
  }
  let admin_row = load_admin(&context, &admin).await?;
  let current_password = data.current_password.clone();
  let verify_admin = admin_row.clone();
  let valid = spawn_blocking(move || verify_admin.verify_password(&current_password)).await?;
  if !valid {
    return Err(LemmyErrorType::IncorrectLogin.into());
  }
  let updated =
    InstallationAdmin::update_password(&mut context.pool(), admin.id, &data.new_password).await?;
  InstallationAdminSession::revoke_all_for_admin(&mut context.pool(), admin.id).await?;
  let target_id = admin.id.to_string();
  record_installation_admin_action(
    &mut context.pool(),
    &updated,
    "admin.password_change",
    "admin",
    Some(&target_id),
    json!({"username": &updated.username}),
  )
  .await?;
  let mut response = HttpResponse::Ok().json(SuccessResponse::default());
  response.add_removal_cookie_0_18(&remove_installation_admin_cookie(
    context.settings().tls_enabled,
  ))?;
  Ok(response)
}

pub async fn installation_list_admins(
  _admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<Vec<InstallationAdminView>>> {
  let admins = InstallationAdmin::list(&mut context.pool()).await?;
  Ok(Json(admins.into_iter().map(Into::into).collect()))
}

pub async fn installation_create_admin(
  Json(data): Json<InstallationAdminCreate>,
  admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<InstallationAdminView>> {
  let actor = load_admin(&context, &admin).await?;
  let created =
    InstallationAdmin::create(&mut context.pool(), &data.username, &data.password).await?;
  let target_id = created.id.to_string();
  record_installation_admin_action(
    &mut context.pool(),
    &actor,
    "admin.create",
    "admin",
    Some(&target_id),
    json!({"username": &created.username}),
  )
  .await?;
  Ok(Json(created.into()))
}

pub async fn installation_delete_admin(
  id: Path<i64>,
  admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<SuccessResponse>> {
  let id = id.into_inner();
  if id == admin.id {
    return Err(LemmyErrorType::Unknown("cannot delete current administrator".into()).into());
  }
  let actor = load_admin(&context, &admin).await?;
  let target = InstallationAdmin::read(&mut context.pool(), id).await?;
  if InstallationAdmin::count(&mut context.pool()).await? <= 1 {
    return Err(LemmyErrorType::Unknown("cannot delete last administrator".into()).into());
  }
  InstallationAdmin::delete(&mut context.pool(), id).await?;
  let target_id = id.to_string();
  record_installation_admin_action(
    &mut context.pool(),
    &actor,
    "admin.delete",
    "admin",
    Some(&target_id),
    json!({"username": &target.username}),
  )
  .await?;
  Ok(Json(SuccessResponse::default()))
}

pub async fn installation_list_sites(
  _admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<Vec<InstallationSiteView>>> {
  Ok(Json(InstallationSiteView::list(&mut context.pool()).await?))
}

pub async fn installation_get_site(
  id: Path<i32>,
  _admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<InstallationSiteView>> {
  let id = id.into_inner();
  Ok(Json(
    InstallationSiteView::read(&mut context.pool(), LocalSiteId(id)).await?,
  ))
}

pub async fn installation_create_site(
  Json(data): Json<InstallationCreateSite>,
  admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<InstallationSiteView>> {
  let actor = load_admin(&context, &admin).await?;
  let smtp_connection = data
    .smtp_connection
    .map(|value| value.into_inner().trim().to_string());
  let smtp_from_address = data.smtp_from_address.map(|value| value.trim().to_string());
  if let Some(connection) = &smtp_connection {
    validate_smtp_connection(connection)?;
  }
  if let Some(address) = &smtp_from_address {
    validate_smtp_from_address(address)?;
  }
  let scheme = if context.settings().tls_enabled {
    "https"
  } else {
    "http"
  };
  let view = provision_site(
    &mut context.pool(),
    ProvisionSite {
      hostname: data.hostname,
      site_name: data.site_name,
      scheme: scheme.to_string(),
      admin_username: data.admin_username,
      admin_password: data.admin_password.into_inner(),
      admin_email: data.admin_email,
      smtp_connection,
      smtp_from_address,
    },
  )
  .await?;
  context.rate_limit_cell().set_config_for_site(
    view.local_site.id,
    local_site_rate_limit_to_rate_limit_config(&view.local_site_rate_limit),
  );
  invalidate_federation_config(&context, view.local_site.id).await;
  let target_id = view.local_site.id.0.to_string();
  record_installation_admin_action(
    &mut context.pool(),
    &actor,
    "site.create",
    "site",
    Some(&target_id),
    json!({"hostname": &view.local_site.hostname, "site_name": &view.site.name}),
  )
  .await?;
  Ok(Json(view.into()))
}

pub async fn installation_enable_site(
  id: Path<i32>,
  admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<InstallationSiteView>> {
  let id = id.into_inner();
  let actor = load_admin(&context, &admin).await?;
  let local_site_id = LocalSiteId(id);
  enable_site(&mut context.pool(), local_site_id, Some(&actor)).await?;
  invalidate_federation_config(&context, local_site_id).await;
  Ok(Json(
    InstallationSiteView::read(&mut context.pool(), local_site_id).await?,
  ))
}

pub async fn installation_disable_site(
  id: Path<i32>,
  admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<InstallationSiteView>> {
  let id = id.into_inner();
  let actor = load_admin(&context, &admin).await?;
  let local_site_id = LocalSiteId(id);
  disable_site(&mut context.pool(), local_site_id, Some(&actor)).await?;
  invalidate_federation_config(&context, local_site_id).await;
  Ok(Json(
    InstallationSiteView::read(&mut context.pool(), local_site_id).await?,
  ))
}

pub async fn installation_remove_site(
  id: Path<i32>,
  admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<SuccessResponse>> {
  let id = id.into_inner();
  let actor = load_admin(&context, &admin).await?;
  let local_site_id = LocalSiteId(id);
  remove_site(&mut context.pool(), local_site_id, Some(&actor)).await?;
  invalidate_federation_config(&context, local_site_id).await;
  Ok(Json(SuccessResponse::default()))
}

pub async fn installation_change_hostname(
  id: Path<i32>,
  Json(data): Json<InstallationChangeHostname>,
  admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<InstallationSiteView>> {
  let id = id.into_inner();
  let actor = load_admin(&context, &admin).await?;
  let local_site_id = LocalSiteId(id);
  let view = change_hostname(
    &mut context.pool(),
    local_site_id,
    &data.hostname,
    Some(&actor),
  )
  .await?;
  invalidate_federation_config(&context, local_site_id).await;
  Ok(Json(view.into()))
}

pub async fn installation_update_site_email(
  id: Path<i32>,
  Json(data): Json<InstallationSiteEmailUpdate>,
  admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<InstallationSiteView>> {
  let id = id.into_inner();
  let actor = load_admin(&context, &admin).await?;
  let smtp_connection = data
    .smtp_connection
    .map(|value| value.map(|connection| connection.into_inner().trim().to_string()));
  let smtp_from_address = data
    .smtp_from_address
    .map(|value| value.map(|address| address.trim().to_string()));
  if let Some(Some(connection)) = &smtp_connection {
    validate_smtp_connection(connection)?;
  }
  if let Some(Some(address)) = &smtp_from_address {
    validate_smtp_from_address(address)?;
  }

  let local_site_id = LocalSiteId(id);
  let view = update_site_email(
    &mut context.pool(),
    local_site_id,
    smtp_connection,
    smtp_from_address,
    &actor,
  )
  .await?;
  invalidate_site_response(local_site_id).await;
  Ok(Json(view.into()))
}

pub async fn installation_list_removed_sites(
  _admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<Vec<InstallationRemovedSiteView>>> {
  Ok(Json(
    InstallationRemovedSiteView::list(&mut context.pool()).await?,
  ))
}

async fn read_settings_view(context: &LemmyContext) -> LemmyResult<InstallationSettingsView> {
  let db_connection =
    InstallationSetting::get_value(&mut context.pool(), SETTING_SMTP_CONNECTION).await?;
  let db_from_address =
    InstallationSetting::get_value(&mut context.pool(), SETTING_SMTP_FROM_ADDRESS).await?;
  let settings = context.settings();
  let config_email = settings.email.as_ref();

  let (smtp_connection_configured, smtp_connection_source) = if db_connection.is_some() {
    (true, InstallationSettingSource::Database)
  } else if config_email.is_some() {
    (true, InstallationSettingSource::Config)
  } else {
    (false, InstallationSettingSource::Unset)
  };
  let (smtp_from_address, smtp_from_address_source) = if let Some(address) = db_from_address {
    (Some(address), InstallationSettingSource::Database)
  } else if let Some(address) = config_email.map(|email| email.smtp_from_address.clone()) {
    (Some(address), InstallationSettingSource::Config)
  } else {
    (None, InstallationSettingSource::Unset)
  };

  let startup = InstallationStartupSettingsView {
    bind: settings.bind.to_string(),
    port: settings.port,
    tls_enabled: settings.tls_enabled,
    pictrs_configured: settings.pictrs().is_ok(),
    s3_configured: settings.s3().is_some(),
    federation_worker_concurrency: settings.federation.concurrent_sends_per_instance,
    json_logging: settings.json_logging,
  };

  Ok(InstallationSettingsView {
    email: lemmy_db_views_site::installation::InstallationEmailSettingsView {
      smtp_connection_configured,
      smtp_connection_source,
      smtp_from_address,
      smtp_from_address_source,
    },
    site_email_overrides: InstallationSiteEmailOverrideView::list(&mut context.pool()).await?,
    startup,
  })
}

pub async fn installation_get_settings(
  _admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<InstallationSettingsView>> {
  Ok(Json(read_settings_view(&context).await?))
}

pub async fn installation_update_email_settings(
  Json(data): Json<InstallationEmailSettingsUpdate>,
  admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<InstallationSettingsView>> {
  let actor = load_admin(&context, &admin).await?;

  if let Some(Some(connection)) = &data.smtp_connection {
    validate_smtp_connection(connection)?;
  }
  if let Some(Some(address)) = &data.smtp_from_address {
    validate_smtp_from_address(address)?;
  }

  let current_connection =
    InstallationSetting::get_value(&mut context.pool(), SETTING_SMTP_CONNECTION).await?;
  let current_from_address =
    InstallationSetting::get_value(&mut context.pool(), SETTING_SMTP_FROM_ADDRESS).await?;
  let mut changed_connection = false;
  let mut changed_from = false;
  match data.smtp_connection {
    Some(Some(connection)) => {
      let value = connection.into_inner().trim().to_string();
      if current_connection.as_deref() != Some(value.as_str()) {
        InstallationSetting::set(
          &mut context.pool(),
          SETTING_SMTP_CONNECTION,
          &value,
          Some(actor.id),
        )
        .await?;
        changed_connection = true;
      }
    }
    Some(None) => {
      if current_connection.is_some() {
        InstallationSetting::clear(&mut context.pool(), SETTING_SMTP_CONNECTION).await?;
        changed_connection = true;
      }
    }
    None => {}
  }
  match data.smtp_from_address {
    Some(Some(address)) => {
      let value = address.trim().to_string();
      if current_from_address.as_deref() != Some(value.as_str()) {
        InstallationSetting::set(
          &mut context.pool(),
          SETTING_SMTP_FROM_ADDRESS,
          &value,
          Some(actor.id),
        )
        .await?;
        changed_from = true;
      }
    }
    Some(None) => {
      if current_from_address.is_some() {
        InstallationSetting::clear(&mut context.pool(), SETTING_SMTP_FROM_ADDRESS).await?;
        changed_from = true;
      }
    }
    None => {}
  }

  if changed_connection || changed_from {
    refresh_installation_email_config(&mut context.pool()).await?;
    record_installation_admin_action(
      &mut context.pool(),
      &actor,
      "settings.email_update",
      "settings",
      Some("email"),
      json!({
        "smtp_connection_changed": changed_connection,
        "smtp_from_address_changed": changed_from,
      }),
    )
    .await?;
  }

  Ok(Json(read_settings_view(&context).await?))
}

pub async fn installation_list_denylist(
  _admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<Vec<InstallationDenylistEntryView>>> {
  let entries = InstallationInstanceDenylist::list_all(&mut context.pool()).await?;
  Ok(Json(entries.into_iter().map(Into::into).collect()))
}

pub async fn installation_create_denylist(
  Json(data): Json<InstallationDenylistCreate>,
  admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<InstallationDenylistEntryView>> {
  let actor = load_admin(&context, &admin).await?;
  let domain = normalize_denylist_domain(&data.domain)?;
  let local_hostnames = LocalSite::list_hostnames(&mut context.pool()).await?;
  if local_hostnames.iter().any(|hostname| {
    hostname
      .split(':')
      .next()
      .unwrap_or(hostname)
      .eq_ignore_ascii_case(&domain)
  }) {
    return Err(LemmyErrorType::CantBlockLocalInstance.into());
  }
  let reason = data.reason.trim();
  if reason.is_empty() {
    return Err(LemmyErrorType::Unknown("denylist reason is required".into()).into());
  }
  let expires_at = check_expire_time(data.expires_at)?;
  let entry = InstallationInstanceDenylist::create(
    &mut context.pool(),
    &InstallationInstanceDenylistInsertForm {
      domain,
      reason: reason.to_string(),
      expires_at,
      created_by: Some(actor.id),
    },
  )
  .await?;
  invalidate_all_federation_configs(&context).await;
  let target_id = entry.id.to_string();
  record_installation_admin_action(
    &mut context.pool(),
    &actor,
    "denylist.create",
    "instance_denylist",
    Some(&target_id),
    json!({"domain": &entry.domain, "reason": &entry.reason, "expires_at": entry.expires_at}),
  )
  .await?;
  Ok(Json(entry.into()))
}

pub async fn installation_delete_denylist(
  id: Path<i32>,
  admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<SuccessResponse>> {
  let id = id.into_inner();
  let actor = load_admin(&context, &admin).await?;
  let entry = InstallationInstanceDenylist::read(&mut context.pool(), id).await?;
  InstallationInstanceDenylist::delete(&mut context.pool(), id).await?;
  invalidate_all_federation_configs(&context).await;
  let target_id = id.to_string();
  record_installation_admin_action(
    &mut context.pool(),
    &actor,
    "denylist.delete",
    "instance_denylist",
    Some(&target_id),
    json!({"domain": &entry.domain}),
  )
  .await?;
  Ok(Json(SuccessResponse::default()))
}

pub async fn installation_list_media_deletion_queue(
  Query(params): Query<InstallationMediaDeletionParams>,
  _admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<PagedResponse<InstallationMediaDeletionView>>> {
  Ok(Json(
    InstallationMediaDeletionView::list(&mut context.pool(), params.page_cursor, params.limit)
      .await?,
  ))
}

pub async fn installation_retry_media_deletion_queue(
  Json(data): Json<InstallationMediaRetryRequest>,
  admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<InstallationMediaRetryResponse>> {
  let actor = load_admin(&context, &admin).await?;
  let mut explicit_media_ids = data
    .media_ids
    .map(|ids| -> LemmyResult<Vec<i64>> {
      if ids.len() > MAX_MEDIA_RETRY_BATCH {
        return Err(LemmyErrorType::InvalidBodyField.into());
      }
      let mut seen = HashSet::with_capacity(ids.len());
      Ok(ids.into_iter().filter(|id| seen.insert(*id)).collect())
    })
    .transpose()?;
  MediaDeletionQueueRow::remove_stale(&mut context.pool()).await?;

  let media_ids = match explicit_media_ids.take() {
    Some(ids) => ids,
    None => {
      let limit = i64::try_from(MAX_MEDIA_RETRY_BATCH)
        .map_err(|_| LemmyErrorType::InvalidBodyField)?;
      MediaObject::list_deletion_queue_limited(&mut context.pool(), limit)
        .await?
        .into_iter()
        .map(|(media, _)| media.id)
        .collect()
    }
  };

  let mut attempted = 0;
  let mut deleted = 0;
  let mut failed = 0;
  for media_id in media_ids {
    if MediaDeletionQueueRow::read(&mut context.pool(), media_id)
      .await?
      .is_none()
    {
      continue;
    }
    let Some(media) = MediaObject::read(&mut context.pool(), media_id).await? else {
      continue;
    };
    attempted += 1;
    match delete_queued_image_alias_with_outcome(&media.canonical_pictrs_alias, &context).await {
      Ok(QueuedMediaDeletionOutcome::Deleted) => deleted += 1,
      Ok(QueuedMediaDeletionOutcome::Released | QueuedMediaDeletionOutcome::Missing) => {}
      Err(_) => failed += 1,
    }
  }
  let remaining = usize::try_from(MediaDeletionQueueRow::count(&mut context.pool()).await?)
    .map_err(|_| LemmyErrorType::InvalidBodyField)?;
  if attempted > 0 {
    record_installation_admin_action(
      &mut context.pool(),
      &actor,
      "media.retry",
      "media_deletion_queue",
      Some("queue"),
      json!({
        "attempted": attempted,
        "deleted": deleted,
        "failed": failed,
        "remaining": remaining,
      }),
    )
    .await?;
  }
  Ok(Json(InstallationMediaRetryResponse {
    attempted,
    deleted,
    failed,
    remaining,
  }))
}

pub async fn installation_list_audit(
  Query(params): Query<InstallationAuditLogParams>,
  _admin: InstallationAdminAuth,
  context: Data<LemmyContext>,
) -> LemmyResult<Json<PagedResponse<InstallationAuditLog>>> {
  Ok(Json(
    InstallationAuditLogQuery {
      page_cursor: params.page_cursor,
      limit: params.limit,
    }
    .list(&mut context.pool())
    .await?,
  ))
}
