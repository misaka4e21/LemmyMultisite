use crate::source::installation_instance_denylist::{
  InstallationInstanceDenylist, InstallationInstanceDenylistInsertForm,
};
use chrono::Utc;
use diesel::{
  BoolExpressionMethods, ExpressionMethods, OptionalExtension, QueryDsl,
  dsl::{delete, insert_into},
};
use diesel_async::RunQueryDsl;
use lemmy_db_schema_file::schema::installation_instance_denylist;
use lemmy_diesel_utils::connection::{DbPool, get_conn};
use lemmy_utils::error::{LemmyErrorExt, LemmyErrorType, LemmyResult};
use url::Host;

pub fn normalize_denylist_domain(input: &str) -> LemmyResult<String> {
  let domain = input.trim().trim_end_matches('.').to_lowercase();
  if domain.is_empty()
    || domain.contains('/')
    || domain.contains(':')
    || domain.contains('@')
    || domain.chars().any(char::is_whitespace)
  {
    return Err(LemmyErrorType::InvalidUrl.into());
  }
  match Host::parse(&domain) {
    Ok(Host::Domain(domain)) if !domain.is_empty() => Ok(domain),
    Ok(Host::Ipv4(ip)) => Ok(ip.to_string()),
    _ => Err(LemmyErrorType::InvalidUrl.into()),
  }
}

impl InstallationInstanceDenylist {
  pub async fn create(
    pool: &mut DbPool<'_>,
    form: &InstallationInstanceDenylistInsertForm,
  ) -> LemmyResult<Self> {
    let domain = normalize_denylist_domain(&form.domain)?;
    if Self::read_by_domain(pool, &domain).await?.is_some() {
      return Err(LemmyErrorType::AlreadyExists.into());
    }
    let conn = &mut get_conn(pool).await?;
    insert_into(installation_instance_denylist::table)
      .values(InstallationInstanceDenylistInsertForm {
        domain,
        reason: form.reason.clone(),
        expires_at: form.expires_at,
        created_by: form.created_by,
      })
      .get_result::<Self>(conn)
      .await
      .with_lemmy_type(LemmyErrorType::CouldntCreate)
  }

  pub async fn read(pool: &mut DbPool<'_>, id: i32) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    installation_instance_denylist::table
      .find(id)
      .first(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)
  }

  pub async fn read_by_domain(pool: &mut DbPool<'_>, domain: &str) -> LemmyResult<Option<Self>> {
    let domain = normalize_denylist_domain(domain)?;
    let conn = &mut get_conn(pool).await?;
    installation_instance_denylist::table
      .filter(installation_instance_denylist::domain.eq(domain))
      .first(conn)
      .await
      .optional()
      .with_lemmy_type(LemmyErrorType::NotFound)
  }

  pub async fn list_all(pool: &mut DbPool<'_>) -> LemmyResult<Vec<Self>> {
    let conn = &mut get_conn(pool).await?;
    installation_instance_denylist::table
      .order_by(installation_instance_denylist::id)
      .load(conn)
      .await
      .map_err(Into::into)
  }

  pub async fn list_active(pool: &mut DbPool<'_>) -> LemmyResult<Vec<Self>> {
    let conn = &mut get_conn(pool).await?;
    installation_instance_denylist::table
      .filter(
        installation_instance_denylist::expires_at
          .is_null()
          .or(installation_instance_denylist::expires_at.gt(Utc::now())),
      )
      .order_by(installation_instance_denylist::id)
      .load(conn)
      .await
      .map_err(Into::into)
  }

  pub async fn list_active_domains(pool: &mut DbPool<'_>) -> LemmyResult<Vec<String>> {
    Ok(
      Self::list_active(pool)
        .await?
        .into_iter()
        .map(|entry| entry.domain)
        .collect(),
    )
  }

  pub async fn delete(pool: &mut DbPool<'_>, id: i32) -> LemmyResult<usize> {
    let conn = &mut get_conn(pool).await?;
    delete(installation_instance_denylist::table.find(id))
      .execute(conn)
      .await
      .with_lemmy_type(LemmyErrorType::Deleted)
  }

  pub async fn delete_expired(pool: &mut DbPool<'_>) -> LemmyResult<usize> {
    let conn = &mut get_conn(pool).await?;
    delete(
      installation_instance_denylist::table.filter(
        installation_instance_denylist::expires_at
          .is_not_null()
          .and(installation_instance_denylist::expires_at.lt(Utc::now())),
      ),
    )
    .execute(conn)
    .await
    .with_lemmy_type(LemmyErrorType::Deleted)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use chrono::Duration;
  use lemmy_diesel_utils::connection::build_db_pool_for_tests;
  use serial_test::serial;
  use uuid::Uuid;

  #[tokio::test]
  #[serial]
  async fn installation_denylist_filters_expired_entries() -> LemmyResult<()> {
    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();
    let suffix = Uuid::new_v4().simple().to_string();
    let active_domain = format!("active-{suffix}.example");
    let expired_domain = format!("expired-{suffix}.example");

    let active = InstallationInstanceDenylist::create(
      pool,
      &InstallationInstanceDenylistInsertForm {
        domain: active_domain.to_uppercase(),
        reason: "spam".to_string(),
        expires_at: None,
        created_by: None,
      },
    )
    .await?;
    assert_eq!(active.domain, active_domain);

    InstallationInstanceDenylist::create(
      pool,
      &InstallationInstanceDenylistInsertForm {
        domain: expired_domain.clone(),
        reason: "old spam".to_string(),
        expires_at: Some(Utc::now() - Duration::minutes(1)),
        created_by: None,
      },
    )
    .await?;

    let active_domains = InstallationInstanceDenylist::list_active_domains(pool).await?;
    assert!(active_domains.contains(&active_domain));
    assert!(!active_domains.contains(&expired_domain));
    assert!(normalize_denylist_domain("https://example.com").is_err());
    assert!(normalize_denylist_domain("example.com:443").is_err());

    assert_eq!(InstallationInstanceDenylist::delete_expired(pool).await?, 1);
    assert!(InstallationInstanceDenylist::delete(pool, active.id).await? > 0);
    Ok(())
  }
}
