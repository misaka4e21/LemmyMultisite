use crate::source::installation_admin::{InstallationAdmin, InstallationAdminInsertForm};
use bcrypt::{DEFAULT_COST, hash, verify};
use chrono::Utc;
use diesel::{
  ExpressionMethods, OptionalExtension, QueryDsl,
  dsl::{count_star, delete, insert_into, update},
};
use diesel_async::RunQueryDsl;
use lemmy_db_schema_file::schema::installation_admin;
use lemmy_diesel_utils::connection::{DbPool, get_conn};
use lemmy_utils::{
  error::{LemmyErrorExt, LemmyErrorType, LemmyResult},
  utils::validation::password_length_check,
};

impl InstallationAdmin {
  pub async fn create(pool: &mut DbPool<'_>, username: &str, password: &str) -> LemmyResult<Self> {
    let username = username.trim();
    if username.is_empty() {
      return Err(LemmyErrorType::InvalidName.into());
    }
    password_length_check(password)?;
    if Self::read_by_username(pool, username).await?.is_some() {
      return Err(LemmyErrorType::AlreadyExists.into());
    }
    let password_encrypted = hash(password, DEFAULT_COST)
      .map_err(|e| LemmyErrorType::Unknown(format!("password hash failed: {e}")))?;
    let conn = &mut get_conn(pool).await?;
    insert_into(installation_admin::table)
      .values(&InstallationAdminInsertForm {
        username: username.to_string(),
        password_encrypted,
      })
      .get_result::<Self>(conn)
      .await
      .with_lemmy_type(LemmyErrorType::CouldntCreate)
  }

  pub async fn list(pool: &mut DbPool<'_>) -> LemmyResult<Vec<Self>> {
    let conn = &mut get_conn(pool).await?;
    installation_admin::table
      .order_by(installation_admin::id)
      .load(conn)
      .await
      .map_err(Into::into)
  }

  pub async fn count(pool: &mut DbPool<'_>) -> LemmyResult<i64> {
    let conn = &mut get_conn(pool).await?;
    installation_admin::table
      .select(count_star())
      .first(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)
  }

  pub async fn delete(pool: &mut DbPool<'_>, id: i64) -> LemmyResult<usize> {
    let conn = &mut get_conn(pool).await?;
    delete(installation_admin::table.find(id))
      .execute(conn)
      .await
      .with_lemmy_type(LemmyErrorType::Deleted)
  }

  pub async fn update_password(
    pool: &mut DbPool<'_>,
    id: i64,
    new_password: &str,
  ) -> LemmyResult<Self> {
    password_length_check(new_password)?;
    let password_encrypted = hash(new_password, DEFAULT_COST)
      .map_err(|e| LemmyErrorType::Unknown(format!("password hash failed: {e}")))?;
    let conn = &mut get_conn(pool).await?;
    update(installation_admin::table.find(id))
      .set((
        installation_admin::password_encrypted.eq(password_encrypted),
        installation_admin::updated_at.eq(Some(Utc::now())),
      ))
      .get_result::<Self>(conn)
      .await
      .with_lemmy_type(LemmyErrorType::CouldntUpdate)
  }

  pub async fn read_by_username(
    pool: &mut DbPool<'_>,
    username: &str,
  ) -> LemmyResult<Option<Self>> {
    let conn = &mut get_conn(pool).await?;
    installation_admin::table
      .filter(installation_admin::username.eq(username))
      .first(conn)
      .await
      .optional()
      .with_lemmy_type(LemmyErrorType::NotFound)
  }

  pub async fn read(pool: &mut DbPool<'_>, id: i64) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    installation_admin::table
      .find(id)
      .first(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)
  }

  pub fn verify_password(&self, password: &str) -> bool {
    verify(password, &self.password_encrypted).unwrap_or(false)
  }

  pub fn verify_password_or_dummy(password_encrypted: Option<&str>, password: &str) -> bool {
    crate::impls::password::verify_password_or_dummy(password, password_encrypted)
  }

  pub async fn bootstrap(pool: &mut DbPool<'_>, username: &str, password: &str) -> LemmyResult<()> {
    if Self::read_by_username(pool, username).await?.is_none() {
      Self::create(pool, username, password).await?;
    }
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use chrono::Utc;
  use lemmy_diesel_utils::connection::build_db_pool_for_tests;
  use serial_test::serial;

  #[tokio::test]
  #[serial]
  async fn installation_admin_credentials() -> LemmyResult<()> {
    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();
    let username = format!(
      "installation_admin_{}",
      Utc::now().timestamp_nanos_opt().unwrap_or_default()
    );
    let admin = InstallationAdmin::create(pool, &username, "secret-password").await?;
    assert!(admin.verify_password("secret-password"));
    assert!(!admin.verify_password("wrong-password"));
    assert_eq!(
      InstallationAdmin::read_by_username(pool, &username)
        .await?
        .map(|a| a.id),
      Some(admin.id)
    );
    assert!(
      InstallationAdmin::list(pool)
        .await?
        .iter()
        .any(|a| a.id == admin.id)
    );
    assert!(
      InstallationAdmin::create(pool, &username, "valid-password")
        .await
        .is_err()
    );
    assert!(
      InstallationAdmin::create(pool, "short_pw_admin", "short")
        .await
        .is_err()
    );
    let updated = InstallationAdmin::update_password(pool, admin.id, "new-valid-password").await?;
    assert!(updated.verify_password("new-valid-password"));

    let suffix = Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let bad_bootstrap = format!("bad_bootstrap_{suffix}");
    assert!(
      InstallationAdmin::bootstrap(pool, &bad_bootstrap, "short")
        .await
        .is_err()
    );
    let good_bootstrap = format!("good_bootstrap_{suffix}");
    InstallationAdmin::bootstrap(pool, &good_bootstrap, "valid-password").await?;
    let boot_admin = InstallationAdmin::read_by_username(pool, &good_bootstrap)
      .await?
      .ok_or(LemmyErrorType::NotFound)?;
    assert!(boot_admin.verify_password("valid-password"));
    InstallationAdmin::delete(pool, boot_admin.id).await?;
    InstallationAdmin::delete(pool, admin.id).await?;
    Ok(())
  }

  #[test]
  fn unknown_and_wrong_password_use_the_same_verifier() {
    let admin = InstallationAdmin {
      id: 1,
      username: "admin".into(),
      password_encrypted: bcrypt::hash("valid-password", DEFAULT_COST).expect("hash"),
      created_at: Utc::now(),
      updated_at: None,
    };
    assert!(!InstallationAdmin::verify_password_or_dummy(None, "wrong"));
    assert!(!InstallationAdmin::verify_password_or_dummy(
      Some(&admin.password_encrypted),
      "wrong"
    ));
    assert!(InstallationAdmin::verify_password_or_dummy(
      Some(&admin.password_encrypted),
      "valid-password"
    ));
  }
}
