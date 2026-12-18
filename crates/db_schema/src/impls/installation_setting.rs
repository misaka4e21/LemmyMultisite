use crate::source::installation_setting::{
  InstallationSetting, InstallationSettingForm, is_allowed_setting_key,
};
use chrono::Utc;
use diesel::{
  ExpressionMethods, OptionalExtension, QueryDsl,
  dsl::{delete, insert_into},
};
use diesel_async::RunQueryDsl;
use lemmy_db_schema_file::schema::installation_setting;
use lemmy_diesel_utils::connection::{DbPool, get_conn};
use lemmy_utils::error::{LemmyErrorExt, LemmyErrorType, LemmyResult};

fn ensure_allowed_key(key: &str) -> LemmyResult<()> {
  if is_allowed_setting_key(key) {
    Ok(())
  } else {
    Err(LemmyErrorType::Unknown(format!("unsupported installation setting: {key}")).into())
  }
}

impl InstallationSetting {
  pub async fn get(pool: &mut DbPool<'_>, key: &str) -> LemmyResult<Option<Self>> {
    ensure_allowed_key(key)?;
    let conn = &mut get_conn(pool).await?;
    installation_setting::table
      .find(key)
      .first(conn)
      .await
      .optional()
      .with_lemmy_type(LemmyErrorType::NotFound)
  }

  pub async fn get_value(pool: &mut DbPool<'_>, key: &str) -> LemmyResult<Option<String>> {
    Ok(Self::get(pool, key).await?.map(|setting| setting.value))
  }

  pub async fn list_all(pool: &mut DbPool<'_>) -> LemmyResult<Vec<Self>> {
    let conn = &mut get_conn(pool).await?;
    installation_setting::table
      .order_by(installation_setting::key)
      .load(conn)
      .await
      .map_err(Into::into)
  }

  pub async fn set(
    pool: &mut DbPool<'_>,
    key: &str,
    value: &str,
    updated_by: Option<i64>,
  ) -> LemmyResult<Self> {
    ensure_allowed_key(key)?;
    let now = Utc::now();
    let conn = &mut get_conn(pool).await?;
    insert_into(installation_setting::table)
      .values(&InstallationSettingForm {
        key: key.to_string(),
        value: value.to_string(),
        updated_by,
        updated_at: now,
      })
      .on_conflict(installation_setting::key)
      .do_update()
      .set((
        installation_setting::value.eq(value),
        installation_setting::updated_by.eq(updated_by),
        installation_setting::updated_at.eq(now),
      ))
      .get_result::<Self>(conn)
      .await
      .with_lemmy_type(LemmyErrorType::CouldntUpdate)
  }

  pub async fn clear(pool: &mut DbPool<'_>, key: &str) -> LemmyResult<usize> {
    ensure_allowed_key(key)?;
    let conn = &mut get_conn(pool).await?;
    delete(installation_setting::table.filter(installation_setting::key.eq(key)))
      .execute(conn)
      .await
      .with_lemmy_type(LemmyErrorType::CouldntUpdate)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::source::installation_admin::InstallationAdmin;
  use lemmy_diesel_utils::connection::build_db_pool_for_tests;
  use serial_test::serial;
  use uuid::Uuid;

  #[tokio::test]
  #[serial]
  async fn installation_settings_get_set_and_clear() -> LemmyResult<()> {
    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();
    let suffix = Uuid::new_v4().simple().to_string();
    let admin =
      InstallationAdmin::create(pool, &format!("setting_admin_{suffix}"), "valid-password").await?;

    assert!(
      InstallationSetting::get(pool, "smtp_connection")
        .await?
        .is_none()
    );
    InstallationSetting::set(
      pool,
      "smtp_connection",
      "smtps://mail.example:465",
      Some(admin.id),
    )
    .await?;
    assert_eq!(
      InstallationSetting::get_value(pool, "smtp_connection").await?,
      Some("smtps://mail.example:465".to_string())
    );
    assert!(
      InstallationSetting::set(pool, "unknown", "value", None)
        .await
        .is_err()
    );

    assert_eq!(
      InstallationSetting::clear(pool, "smtp_connection").await?,
      1
    );
    assert!(
      InstallationSetting::get(pool, "smtp_connection")
        .await?
        .is_none()
    );
    InstallationAdmin::delete(pool, admin.id).await?;
    Ok(())
  }
}
