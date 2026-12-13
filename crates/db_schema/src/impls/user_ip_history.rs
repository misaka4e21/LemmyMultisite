use crate::source::{
  local_user::LocalUser,
  user_ip_history::{UserIpHistory, UserIpHistoryInsertForm},
};
use diesel::{
  ExpressionMethods, QueryDsl,
  dsl::{insert_into, sql_query},
  sql_types::{BigInt, Integer},
  upsert::excluded,
};
use diesel_async::{AsyncConnection, RunQueryDsl, pg::AsyncPgConnection};
use ipnet::IpNet;
use lemmy_db_schema_file::{
  newtypes::LocalUserId,
  schema::user_ip_history::{dsl::user_ip_history, ip_address, last_seen_at, user_id},
};
use lemmy_diesel_utils::connection::{DbPool, get_conn};
use lemmy_utils::error::{LemmyError, LemmyErrorExt, LemmyErrorType, LemmyResult};
use time::OffsetDateTime;

impl UserIpHistory {
  /// Store a login address and keep only the most recent `limit` rows for the account.
  pub async fn record(
    pool: &mut DbPool<'_>,
    user_id_: LocalUserId,
    ip: IpNet,
    limit: i32,
  ) -> LemmyResult<()> {
    let conn = &mut get_conn(pool).await?;
    conn
      .transaction::<(), LemmyError, _>(async |conn| {
        Self::record_in_conn(conn, user_id_, ip, limit).await
      })
      .await
  }

  pub async fn record_in_conn(
    conn: &mut AsyncPgConnection,
    user_id_: LocalUserId,
    ip: IpNet,
    limit: i32,
  ) -> LemmyResult<()> {
    LocalUser::update_last_ip_in_conn(conn, user_id_, ip).await?;
    if limit <= 0 {
      return Ok(());
    }

    let now = OffsetDateTime::now_utc();
    let form = UserIpHistoryInsertForm {
      user_id: user_id_,
      ip_address: ip,
      first_seen_at: now,
      last_seen_at: now,
    };
    insert_into(user_ip_history)
      .values(&form)
      .on_conflict((user_id, ip_address))
      .do_update()
      .set(last_seen_at.eq(excluded(last_seen_at)))
      .execute(conn)
      .await
      .with_lemmy_type(LemmyErrorType::CouldntUpdate)?;

    sql_query(
      "DELETE FROM user_ip_history WHERE user_id = $1 AND id NOT IN (\
       SELECT id FROM user_ip_history WHERE user_id = $1 ORDER BY last_seen_at DESC LIMIT $2)",
    )
    .bind::<Integer, _>(user_id_.0)
    .bind::<BigInt, _>(i64::from(limit))
    .execute(conn)
    .await
    .with_lemmy_type(LemmyErrorType::Deleted)?;
    Ok(())
  }

  pub async fn list_for_user(
    pool: &mut DbPool<'_>,
    user_id_: LocalUserId,
  ) -> LemmyResult<Vec<Self>> {
    let conn = &mut get_conn(pool).await?;
    user_ip_history
      .filter(user_id.eq(user_id_))
      .order(last_seen_at.desc())
      .load(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::source::{
    instance::Instance,
    local_user::{LocalUser, LocalUserInsertForm},
    login_token::{LoginToken, LoginTokenCreateForm},
    person::{Person, PersonInsertForm},
  };
  use diesel::{QueryDsl, sql_types::Text};
  use diesel_async::RunQueryDsl;
  use ipnet::IpNet;
  use lemmy_db_schema_file::schema::local_user;
  use lemmy_diesel_utils::{
    connection::{build_db_pool_for_tests, get_conn},
    sensitive::SensitiveString,
    traits::Crud,
  };
  use lemmy_utils::error::LemmyResult;
  use pretty_assertions::assert_eq;
  use serial_test::serial;

  #[tokio::test]
  #[serial]
  async fn records_and_prunes_ip_history() -> LemmyResult<()> {
    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();
    let instance = Instance::read_or_create(pool, "ip-history.example").await?;
    let person = Person::create(
      pool,
      &PersonInsertForm::test_form(instance.id, "ip_history"),
    )
    .await?;
    let user = LocalUser::create(pool, &LocalUserInsertForm::test_form(person.id), vec![]).await?;

    let first: IpNet = "203.0.113.1/32".parse()?;
    let second: IpNet = "203.0.113.2/32".parse()?;
    let third: IpNet = "203.0.113.3/32".parse()?;
    let fourth: IpNet = "203.0.113.4/32".parse()?;

    UserIpHistory::record(pool, user.id, first, 2).await?;
    UserIpHistory::record(pool, user.id, first, 2).await?;
    let history = UserIpHistory::list_for_user(pool, user.id).await?;
    assert_eq!(1, history.len());
    assert_eq!(first, history[0].ip_address);

    UserIpHistory::record(pool, user.id, second, 2).await?;
    UserIpHistory::record(pool, user.id, third, 2).await?;
    let history = UserIpHistory::list_for_user(pool, user.id).await?;
    assert_eq!(2, history.len());
    assert!(!history.iter().any(|row| row.ip_address == first));

    UserIpHistory::record(pool, user.id, fourth, 0).await?;
    let history = UserIpHistory::list_for_user(pool, user.id).await?;
    assert_eq!(2, history.len());
    let conn = &mut get_conn(pool).await?;
    let stored = local_user::table
      .find(user.id)
      .select(local_user::last_ip)
      .first::<Option<IpNet>>(conn)
      .await?;
    assert_eq!(Some(fourth), stored);

    Person::delete(pool, person.id).await?;
    Instance::delete(pool, instance.id).await?;
    Ok(())
  }

  #[tokio::test]
  #[serial]
  async fn migration_backfill_sets_last_ip_and_history() -> LemmyResult<()> {
    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();
    let instance = Instance::read_or_create(pool, "ip-backfill.example").await?;
    let site = crate::source::site::Site::create(
      pool,
      &crate::source::site::SiteUpsertForm::new("backfill".into(), instance.id),
    )
    .await?;
    let system = Person::create(pool, &PersonInsertForm::test_form(instance.id, "backfill_system"))
      .await?;
    let local_site = crate::source::local_site::LocalSite::create(
      pool,
      &crate::source::local_site::LocalSiteInsertForm::new(
        site.id,
        system.id,
        instance.domain.clone(),
      ),
    )
    .await?;
    let person =
      Person::create(pool, &PersonInsertForm::test_form(instance.id, "backfill_user")).await?;
    let user = LocalUser::create(
      pool,
      &LocalUserInsertForm {
        local_site_id: local_site.id,
        ..LocalUserInsertForm::test_form(person.id)
      },
      vec![],
    )
    .await?;

    let old = LoginToken::create(
      pool,
      &LoginTokenCreateForm {
        token: SensitiveString::from("backfill-old".to_string()),
        user_id: user.id,
        ip: Some("203.0.113.1".into()),
        ip_address: Some("203.0.113.1/32".parse()?),
        user_agent: None,
        feed_only: false,
      },
    )
    .await?;
    let new = LoginToken::create(
      pool,
      &LoginTokenCreateForm {
        token: SensitiveString::from("backfill-new".to_string()),
        user_id: user.id,
        ip: Some("203.0.113.2".into()),
        ip_address: Some("203.0.113.2/32".parse()?),
        user_agent: None,
        feed_only: false,
      },
    )
    .await?;
    LoginToken::create(
      pool,
      &LoginTokenCreateForm {
        token: SensitiveString::from("backfill-feed".to_string()),
        user_id: user.id,
        ip: Some("198.51.100.9".into()),
        ip_address: Some("198.51.100.9/32".parse()?),
        user_agent: None,
        feed_only: true,
      },
    )
    .await?;
    let conn = &mut get_conn(pool).await?;
    diesel::sql_query("UPDATE login_token SET published_at = now() - interval '1 hour' WHERE token = $1")
      .bind::<Text, _>(&old.token)
      .execute(conn)
      .await?;
    diesel::sql_query("UPDATE login_token SET published_at = now() WHERE token = $1")
      .bind::<Text, _>(&new.token)
      .execute(conn)
      .await?;

    diesel::sql_query(
      "UPDATE local_user SET last_ip = latest.ip_address FROM (SELECT DISTINCT ON (user_id) user_id, ip_address FROM login_token WHERE feed_only = FALSE AND ip_address IS NOT NULL ORDER BY user_id, published_at DESC) latest WHERE local_user.id = latest.user_id",
    )
    .execute(conn)
    .await?;
    diesel::sql_query(
      "INSERT INTO user_ip_history (user_id, ip_address, first_seen_at, last_seen_at) SELECT user_id, ip_address, min(published_at), max(published_at) FROM login_token WHERE feed_only = FALSE AND ip_address IS NOT NULL GROUP BY user_id, ip_address ON CONFLICT (user_id, ip_address) DO NOTHING",
    )
    .execute(conn)
    .await?;

    let last_ip = local_user::table
      .find(user.id)
      .select(local_user::last_ip)
      .first::<Option<IpNet>>(conn)
      .await?;
    assert_eq!(Some("203.0.113.2/32".parse::<IpNet>()?), last_ip);
    let registration_ip = local_user::table
      .find(user.id)
      .select(local_user::registration_ip)
      .first::<Option<IpNet>>(conn)
      .await?;
    assert_eq!(None, registration_ip);
    let history = UserIpHistory::list_for_user(pool, user.id).await?;
    assert_eq!(2, history.len());
    assert!(!history.iter().any(|row| row.ip_address == "198.51.100.9/32".parse::<IpNet>().unwrap()));

    crate::source::site::Site::delete(pool, site.id).await?;
    Person::delete(pool, person.id).await?;
    Person::delete(pool, system.id).await?;
    Instance::delete(pool, instance.id).await?;
    Ok(())
  }
}
