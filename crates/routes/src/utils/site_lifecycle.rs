use chrono::Utc;
use diesel::{
  ExpressionMethods, OptionalExtension, QueryDsl,
  dsl::{delete, insert_into, update},
  sql_types::Integer,
};
use diesel_async::{AsyncConnection, RunQueryDsl};
use lemmy_api_utils::{tenant::TenantContext, utils::generate_inbox_url};
use lemmy_db_schema::impls::installation_audit_log::record_installation_admin_action_in_conn;
use lemmy_db_schema::source::{
  installation_admin::InstallationAdmin,
  local_site::{LocalSite, LocalSiteUpdateForm},
  removed_site::RemovedSite,
};
use lemmy_db_schema_file::{
  newtypes::LocalSiteId,
  schema::{instance, local_site, removed_site, site},
};
use lemmy_db_views_site::SiteView;
use lemmy_diesel_utils::{
  connection::{DbPool, get_conn},
  dburl::DbUrl,
  utils::functions::lower,
};
use lemmy_utils::error::{LemmyErrorExt, LemmyErrorType, LemmyResult};
use serde_json::json;
use url::Url;

fn normalize_hostname(hostname: &str) -> LemmyResult<String> {
  let hostname = hostname.trim().to_lowercase();
  let hostname = hostname.split(':').next().unwrap_or_default();
  let hostname = hostname.trim_end_matches('.');
  if hostname.is_empty() || hostname.contains('/') {
    return Err(LemmyErrorType::Unknown("invalid hostname".into()).into());
  }
  Ok(hostname.to_string())
}

pub async fn disable_site(
  pool: &mut DbPool<'_>,
  local_site_id: LocalSiteId,
  admin: Option<&InstallationAdmin>,
) -> LemmyResult<()> {
  let view = SiteView::read_by_id(pool, local_site_id).await?;
  if view.local_site.disabled {
    return Ok(());
  }
  let target_id = local_site_id.0.to_string();
  let conn = &mut get_conn(pool).await?;
  conn
    .transaction::<(), lemmy_utils::error::LemmyError, _>(async |conn| {
      update(local_site::table.find(local_site_id))
        .set((
          local_site::disabled.eq(true),
          local_site::updated_at.eq(Utc::now()),
        ))
        .execute(conn)
        .await
        .with_lemmy_type(LemmyErrorType::CouldntUpdate)?;
      if let Some(admin) = admin {
        record_installation_admin_action_in_conn(
          conn,
          admin,
          "site.disable",
          "site",
          Some(&target_id),
          json!({"hostname": &view.local_site.hostname}),
        )
        .await?;
      }
      Ok(())
    })
    .await?;
  SiteView::invalidate(local_site_id).await;
  TenantContext::invalidate(&view.local_site.hostname).await;
  Ok(())
}

pub async fn enable_site(
  pool: &mut DbPool<'_>,
  local_site_id: LocalSiteId,
  admin: Option<&InstallationAdmin>,
) -> LemmyResult<()> {
  let view = SiteView::read_by_id(pool, local_site_id).await?;
  if !view.local_site.disabled {
    return Ok(());
  }
  let target_id = local_site_id.0.to_string();
  let conn = &mut get_conn(pool).await?;
  conn
    .transaction::<(), lemmy_utils::error::LemmyError, _>(async |conn| {
      update(local_site::table.find(local_site_id))
        .set((
          local_site::disabled.eq(false),
          local_site::updated_at.eq(Utc::now()),
        ))
        .execute(conn)
        .await
        .with_lemmy_type(LemmyErrorType::CouldntUpdate)?;
      if let Some(admin) = admin {
        record_installation_admin_action_in_conn(
          conn,
          admin,
          "site.enable",
          "site",
          Some(&target_id),
          json!({"hostname": &view.local_site.hostname}),
        )
        .await?;
      }
      Ok(())
    })
    .await?;
  SiteView::invalidate(local_site_id).await;
  TenantContext::invalidate(&view.local_site.hostname).await;
  Ok(())
}

pub async fn remove_site(
  pool: &mut DbPool<'_>,
  local_site_id: LocalSiteId,
  admin: Option<&InstallationAdmin>,
) -> LemmyResult<()> {
  let view = SiteView::read_by_id(pool, local_site_id).await?;
  disable_site(pool, local_site_id, None).await?;
  let hostname = view.local_site.hostname.clone();
  let site_id = view.site.id;
  let instance_id = view.site.instance_id;
  let target_id = local_site_id.0.to_string();
  let conn = &mut get_conn(pool).await?;
  conn
    .transaction::<(), lemmy_utils::error::LemmyError, _>(async |conn| {
      insert_into(removed_site::table)
        .values((
          removed_site::hostname.eq(&hostname),
          removed_site::removed_at.eq(Utc::now()),
        ))
        .on_conflict_do_nothing()
        .execute(conn)
        .await?;

      diesel::sql_query(
        "DELETE FROM media_content_reference WHERE serving_site_id = $1 OR local_site_id = $1",
      )
      .bind::<Integer, _>(local_site_id.0)
      .execute(conn)
      .await?;

      delete(local_site::table.find(local_site_id))
        .execute(conn)
        .await?;
      delete(site::table.find(site_id)).execute(conn).await?;
      delete(instance::table.find(instance_id))
        .execute(conn)
        .await?;
      if let Some(admin) = admin {
        record_installation_admin_action_in_conn(
          conn,
          admin,
          "site.remove",
          "site",
          Some(&target_id),
          json!({"hostname": &hostname}),
        )
        .await?;
      }
      Ok(())
    })
    .await?;
  SiteView::invalidate(local_site_id).await;
  TenantContext::invalidate(&hostname).await;
  Ok(())
}

pub async fn change_hostname(
  pool: &mut DbPool<'_>,
  local_site_id: LocalSiteId,
  new_hostname: &str,
  admin: Option<&InstallationAdmin>,
) -> LemmyResult<SiteView> {
  let view = SiteView::read_by_id(pool, local_site_id).await?;
  let new_hostname = normalize_hostname(new_hostname)?;
  if new_hostname == view.local_site.hostname {
    return Ok(view);
  }
  if LocalSite::has_local_content(pool, local_site_id).await? {
    return Err(LemmyErrorType::CouldntUpdate.into());
  }
  if RemovedSite::read_by_hostname(pool, &new_hostname)
    .await?
    .is_some()
  {
    return Err(LemmyErrorType::AlreadyExists.into());
  }

  let connector = &mut get_conn(pool).await?;
  let conflict = local_site::table
    .filter(lower(local_site::hostname).eq(new_hostname.to_lowercase()))
    .select(local_site::id)
    .first::<LocalSiteId>(connector)
    .await
    .optional()?;
  if conflict.is_some() {
    return Err(LemmyErrorType::AlreadyExists.into());
  }

  let old_hostname = view.local_site.hostname.clone();
  let scheme = view.site.ap_id.scheme().to_string();
  let base_url = format!("{scheme}://{new_hostname}");
  let ap_id: Url = Url::parse(&base_url)?;
  let ap_id: DbUrl = ap_id.into();
  let inbox_url = generate_inbox_url(&base_url)?;
  let target_id = local_site_id.0.to_string();

  let conn = &mut get_conn(pool).await?;
  conn
    .transaction::<(), lemmy_utils::error::LemmyError, _>(async |conn| {
      update(local_site::table.find(local_site_id))
        .set((
          local_site::hostname.eq(&new_hostname),
          local_site::updated_at.eq(Utc::now()),
        ))
        .execute(conn)
        .await?;
      update(site::table.find(view.site.id))
        .set((site::ap_id.eq(ap_id), site::inbox_url.eq(inbox_url)))
        .execute(conn)
        .await?;
      update(instance::table.find(view.site.instance_id))
        .set(instance::domain.eq(&new_hostname))
        .execute(conn)
        .await?;
      if let Some(admin) = admin {
        record_installation_admin_action_in_conn(
          conn,
          admin,
          "site.hostname",
          "site",
          Some(&target_id),
          json!({"old_hostname": &old_hostname, "new_hostname": &new_hostname}),
        )
        .await?;
      }
      Ok(())
    })
    .await?;

  TenantContext::invalidate(&old_hostname).await;
  TenantContext::invalidate(&new_hostname).await;
  SiteView::invalidate(local_site_id).await;
  SiteView::read_by_id(pool, local_site_id).await
}

pub async fn update_site_email(
  pool: &mut DbPool<'_>,
  local_site_id: LocalSiteId,
  smtp_connection: Option<Option<String>>,
  smtp_from_address: Option<Option<String>>,
  admin: &InstallationAdmin,
) -> LemmyResult<SiteView> {
  let view = SiteView::read_by_id(pool, local_site_id)
    .await
    .map_err(|_error| LemmyErrorType::NotFound)?;
  let current_connection = view.local_site.smtp_connection.clone();
  let current_from_address = view.local_site.smtp_from_address.clone();
  let next_connection = smtp_connection.unwrap_or_else(|| current_connection.clone());
  let next_from_address = smtp_from_address.unwrap_or_else(|| current_from_address.clone());
  let connection_changed = next_connection != current_connection;
  let from_address_changed = next_from_address != current_from_address;
  if !connection_changed && !from_address_changed {
    return Ok(view);
  }

  let target_id = local_site_id.0.to_string();
  let hostname = view.local_site.hostname.clone();
  let form = LocalSiteUpdateForm {
    smtp_connection: connection_changed.then_some(next_connection),
    smtp_from_address: from_address_changed.then_some(next_from_address),
    updated_at: Some(Some(Utc::now())),
    ..Default::default()
  };

  let conn = &mut get_conn(pool).await?;
  conn
    .transaction::<(), lemmy_utils::error::LemmyError, _>(async |conn| {
      update(local_site::table.find(local_site_id))
        .set(&form)
        .execute(conn)
        .await
        .with_lemmy_type(LemmyErrorType::CouldntUpdate)?;
      record_installation_admin_action_in_conn(
        conn,
        admin,
        "site.email_update",
        "site",
        Some(&target_id),
        json!({
          "smtp_connection_changed": connection_changed,
          "smtp_from_address_changed": from_address_changed,
        }),
      )
      .await?;
      Ok(())
    })
    .await?;

  SiteView::invalidate(local_site_id).await;
  TenantContext::invalidate(&hostname).await;
  SiteView::read_by_id(pool, local_site_id)
    .await
    .map_err(|_error| LemmyErrorType::NotFound.into())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::utils::provision_site::{ProvisionSite, provision_site};
  use diesel::update;
  use lemmy_db_schema::{
    source::{
      instance::Instance,
      media::{MediaObject, MediaObjectInsertForm, MediaReference},
      person::{Person, PersonInsertForm},
      removed_site::RemovedSiteInsertForm,
    },
    test_data::TestData,
  };
  use lemmy_diesel_utils::{connection::build_db_pool_for_tests, traits::Crud};
  use serial_test::serial;

  #[derive(diesel::QueryableByName)]
  struct CountResult {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    count: i64,
  }

  #[tokio::test]
  #[serial]
  async fn disable_and_remove_site() -> LemmyResult<()> {
    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();
    let unique = Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let first_host = format!("lifecycle-a-{unique}.example");
    let second_host = format!("lifecycle-b-{unique}.example");
    let first = provision_site(
      pool,
      ProvisionSite {
        hostname: first_host.clone(),
        site_name: "Lifecycle A".to_string(),
        scheme: "https".to_string(),
        admin_username: "lifecycle_a".to_string(),
        admin_password: "password".to_string(),
        admin_email: None,
        smtp_connection: None,
        smtp_from_address: None,
      },
    )
    .await?;
    let second = provision_site(
      pool,
      ProvisionSite {
        hostname: second_host.clone(),
        site_name: "Lifecycle B".to_string(),
        scheme: "https".to_string(),
        admin_username: "lifecycle_b".to_string(),
        admin_password: "password".to_string(),
        admin_email: None,
        smtp_connection: None,
        smtp_from_address: None,
      },
    )
    .await?;

    disable_site(pool, first.local_site.id, None).await?;
    assert!(SiteView::read_by_hostname(pool, &first_host).await.is_err());
    assert!(SiteView::read_by_hostname(pool, &second_host).await.is_ok());

    remove_site(pool, first.local_site.id, None).await?;
    assert!(
      SiteView::read_by_id(pool, first.local_site.id)
        .await
        .is_err()
    );
    assert!(SiteView::read_by_hostname(pool, &second_host).await.is_ok());

    let duplicate = provision_site(
      pool,
      ProvisionSite {
        hostname: first_host,
        site_name: "Reused".to_string(),
        scheme: "https".to_string(),
        admin_username: "reused".to_string(),
        admin_password: "password".to_string(),
        admin_email: None,
        smtp_connection: None,
        smtp_from_address: None,
      },
    )
    .await;
    assert!(duplicate.is_err());

    Instance::delete(pool, second.site.instance_id).await?;
    Ok(())
  }

  #[tokio::test]
  #[serial]
  async fn hostname_change_is_blocked_after_users() -> LemmyResult<()> {
    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();
    let data = TestData::create(pool).await?;
    Person::delete(pool, data.person.id).await?;
    let unique = Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let old_host = data.local_site.hostname.clone();
    let new_host = format!("renamed-{unique}.example");

    let conn = &mut get_conn(pool).await?;
    update(local_site::table.find(data.local_site.id))
      .set((
        local_site::local_users.eq(0),
        local_site::local_posts.eq(0),
        local_site::local_comments.eq(0),
        local_site::local_communities.eq(0),
      ))
      .execute(conn)
      .await?;

    change_hostname(pool, data.local_site.id, &new_host, None).await?;
    assert!(SiteView::read_by_hostname(pool, &new_host).await.is_ok());
    assert!(SiteView::read_by_hostname(pool, &old_host).await.is_err());

    let content_person = Person::create(
      pool,
      &PersonInsertForm {
        origin_local_site_id: Some(data.local_site.id),
        ..PersonInsertForm::test_form(data.instance.id, "renamed_content")
      },
    )
    .await?;
    let conn = &mut get_conn(pool).await?;
    update(local_site::table.find(data.local_site.id))
      .set((local_site::local_users.eq(0), local_site::disabled.eq(true)))
      .execute(conn)
      .await?;
    assert!(
      change_hostname(
        pool,
        data.local_site.id,
        &format!("blocked-{unique}.example"),
        None
      )
      .await
      .is_err()
    );
    // An empty disabled site can still be renamed.
    Person::delete(pool, content_person.id).await?;
    let disabled_host = format!("disabled-empty-{unique}.example");
    change_hostname(pool, data.local_site.id, &disabled_host, None).await?;
    assert!(
      SiteView::read_by_hostname(pool, &disabled_host)
        .await
        .is_err()
    );
    let conn = &mut get_conn(pool).await?;
    update(local_site::table.find(data.local_site.id))
      .set(local_site::disabled.eq(false))
      .execute(conn)
      .await?;
    SiteView::invalidate(data.local_site.id).await;
    assert!(
      SiteView::read_by_hostname(pool, &disabled_host)
        .await
        .is_ok()
    );

    // Removed hostnames stay reserved.
    let removed_host = format!("removed-{unique}.example");
    RemovedSite::create(
      pool,
      &RemovedSiteInsertForm {
        hostname: removed_host.clone(),
        removed_at: Utc::now(),
      },
    )
    .await?;
    assert!(
      change_hostname(pool, data.local_site.id, &removed_host, None)
        .await
        .is_err()
    );

    data.delete(pool).await
  }

  #[tokio::test]
  #[serial]
  async fn remove_site_clears_cross_site_serving_references() -> LemmyResult<()> {
    use diesel_async::RunQueryDsl;

    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();
    let unique = Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let alpha = provision_site(
      pool,
      ProvisionSite {
        hostname: format!("media-alpha-{unique}.example"),
        site_name: "Alpha".to_string(),
        scheme: "https".to_string(),
        admin_username: "alpha_admin".to_string(),
        admin_password: "valid-password".to_string(),
        admin_email: None,
        smtp_connection: None,
        smtp_from_address: None,
      },
    )
    .await?;
    let beta = provision_site(
      pool,
      ProvisionSite {
        hostname: format!("media-beta-{unique}.example"),
        site_name: "Beta".to_string(),
        scheme: "https".to_string(),
        admin_username: "beta_admin".to_string(),
        admin_password: "valid-password".to_string(),
        admin_email: None,
        smtp_connection: None,
        smtp_from_address: None,
      },
    )
    .await?;

    let media_form = MediaObjectInsertForm {
      content_hash: format!("site-removal-media-{unique}"),
      canonical_pictrs_alias: format!("site_removal_media_{unique}"),
      size_bytes: 10,
      width: 1,
      height: 1,
      content_type: "image/png".to_string(),
      blurhash: None,
    };
    let (media, _) = MediaObject::create_or_read(pool, &media_form).await?;
    let _ =
      MediaReference::register_upload(pool, &media_form, alpha.local_site.id, None, None, "test")
        .await?;
    let _ =
      MediaReference::register_upload(pool, &media_form, beta.local_site.id, None, None, "test")
        .await?;
    MediaReference::replace_content_bindings(
      pool,
      beta.local_site.id,
      "post",
      &format!("post-{unique}"),
      &[(media.id, alpha.local_site.id)],
    )
    .await?;

    remove_site(pool, alpha.local_site.id, None).await?;

    let count = {
      let conn = &mut get_conn(pool).await?;
      diesel::sql_query(
        "SELECT count(*) AS count FROM media_content_reference WHERE serving_site_id = $1",
      )
      .bind::<Integer, _>(alpha.local_site.id.0)
      .get_result::<CountResult>(conn)
      .await?
      .count
    };
    assert_eq!(0, count);
    assert!(MediaReference::exists_for_site(pool, beta.local_site.id, media.id).await?);
    assert!(MediaObject::read(pool, media.id).await?.is_some());

    remove_site(pool, beta.local_site.id, None).await?;
    Ok(())
  }
}
