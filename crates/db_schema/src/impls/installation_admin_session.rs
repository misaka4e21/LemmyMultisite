use crate::source::installation_admin_session::{
  InstallationAdminSession, InstallationAdminSessionInsertForm,
};
use chrono::Utc;
use diesel::{
  ExpressionMethods, OptionalExtension, QueryDsl,
  dsl::{insert_into, update},
};
use diesel_async::RunQueryDsl;
use lemmy_db_schema_file::schema::installation_admin_session;
use lemmy_diesel_utils::connection::{DbPool, get_conn};
use lemmy_utils::error::{LemmyErrorExt, LemmyErrorType, LemmyResult};

impl InstallationAdminSession {
  pub async fn create(
    pool: &mut DbPool<'_>,
    form: &InstallationAdminSessionInsertForm,
  ) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    insert_into(installation_admin_session::table)
      .values(form)
      .get_result::<Self>(conn)
      .await
      .with_lemmy_type(LemmyErrorType::CouldntCreate)
  }

  pub async fn read(pool: &mut DbPool<'_>, id: i64) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    installation_admin_session::table
      .find(id)
      .first(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)
  }

  pub async fn read_active(pool: &mut DbPool<'_>, jti: &str) -> LemmyResult<Option<Self>> {
    let conn = &mut get_conn(pool).await?;
    installation_admin_session::table
      .filter(installation_admin_session::jti.eq(jti))
      .filter(installation_admin_session::revoked_at.is_null())
      .filter(installation_admin_session::expires_at.gt(Utc::now()))
      .first(conn)
      .await
      .optional()
      .with_lemmy_type(LemmyErrorType::NotFound)
  }

  pub async fn list_for_admin(pool: &mut DbPool<'_>, admin_id: i64) -> LemmyResult<Vec<Self>> {
    let conn = &mut get_conn(pool).await?;
    installation_admin_session::table
      .filter(installation_admin_session::admin_id.eq(admin_id))
      .order_by(installation_admin_session::id)
      .load(conn)
      .await
      .map_err(Into::into)
  }

  pub async fn revoke(pool: &mut DbPool<'_>, jti: &str) -> LemmyResult<usize> {
    let conn = &mut get_conn(pool).await?;
    update(
      installation_admin_session::table
        .filter(installation_admin_session::jti.eq(jti))
        .filter(installation_admin_session::revoked_at.is_null()),
    )
    .set(installation_admin_session::revoked_at.eq(Some(Utc::now())))
    .execute(conn)
    .await
    .with_lemmy_type(LemmyErrorType::CouldntUpdate)
  }

  pub async fn revoke_all_for_admin(pool: &mut DbPool<'_>, admin_id: i64) -> LemmyResult<usize> {
    let conn = &mut get_conn(pool).await?;
    update(
      installation_admin_session::table
        .filter(installation_admin_session::admin_id.eq(admin_id))
        .filter(installation_admin_session::revoked_at.is_null()),
    )
    .set(installation_admin_session::revoked_at.eq(Some(Utc::now())))
    .execute(conn)
    .await
    .with_lemmy_type(LemmyErrorType::CouldntUpdate)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::source::installation_admin::InstallationAdmin;
  use chrono::{Duration, Utc};
  use lemmy_diesel_utils::connection::build_db_pool_for_tests;
  use serial_test::serial;
  use uuid::Uuid;

  #[tokio::test]
  #[serial]
  async fn installation_admin_sessions_are_revocable() -> LemmyResult<()> {
    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();
    let suffix = Uuid::new_v4().simple().to_string();
    let admin =
      InstallationAdmin::create(pool, &format!("session_admin_{suffix}"), "valid-password").await?;
    let first = InstallationAdminSession::create(
      pool,
      &InstallationAdminSessionInsertForm {
        admin_id: admin.id,
        jti: Uuid::new_v4().to_string(),
        expires_at: Utc::now() + Duration::hours(1),
        ip: None,
        user_agent: None,
      },
    )
    .await?;
    let second = InstallationAdminSession::create(
      pool,
      &InstallationAdminSessionInsertForm {
        admin_id: admin.id,
        jti: Uuid::new_v4().to_string(),
        expires_at: Utc::now() + Duration::hours(1),
        ip: None,
        user_agent: None,
      },
    )
    .await?;
    assert!(
      InstallationAdminSession::read_active(pool, &first.jti)
        .await?
        .is_some()
    );

    InstallationAdminSession::revoke(pool, &first.jti).await?;
    assert!(
      InstallationAdminSession::read_active(pool, &first.jti)
        .await?
        .is_none()
    );
    assert!(
      InstallationAdminSession::read_active(pool, &second.jti)
        .await?
        .is_some()
    );

    InstallationAdminSession::revoke_all_for_admin(pool, admin.id).await?;
    assert!(
      InstallationAdminSession::read_active(pool, &second.jti)
        .await?
        .is_none()
    );

    let expired = InstallationAdminSession::create(
      pool,
      &InstallationAdminSessionInsertForm {
        admin_id: admin.id,
        jti: Uuid::new_v4().to_string(),
        expires_at: Utc::now() - Duration::minutes(1),
        ip: None,
        user_agent: None,
      },
    )
    .await?;
    assert!(
      InstallationAdminSession::read_active(pool, &expired.jti)
        .await?
        .is_none()
    );

    InstallationAdmin::delete(pool, admin.id).await?;
    assert!(
      InstallationAdminSession::read(pool, first.id)
        .await
        .is_err()
    );
    Ok(())
  }
}
