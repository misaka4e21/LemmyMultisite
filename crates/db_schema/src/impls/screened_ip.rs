use crate::source::screened_ip::{ScreenedIp, ScreenedIpInsertForm, ScreenedIpUpdateForm};
use diesel::{
  ExpressionMethods, OptionalExtension, QueryDsl, SelectableHelper,
  dsl::{exists, insert_into, sql},
  select,
  sql_types::{Bool, Cidr, Inet, Integer},
};
use diesel_async::{RunQueryDsl, pg::AsyncPgConnection};
use ipnet::IpNet;
use lemmy_db_schema_file::{enums::ScreenedIpAction, newtypes::LocalSiteId, schema::screened_ip};
use lemmy_diesel_utils::connection::{DbPool, get_conn};
use lemmy_utils::error::{LemmyErrorExt, LemmyErrorType, LemmyResult};
use std::net::IpAddr;
use time::OffsetDateTime;

impl ScreenedIp {
  pub async fn read_for_site(
    pool: &mut DbPool<'_>,
    id: i32,
    local_site_id: LocalSiteId,
  ) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    screened_ip::table
      .filter(screened_ip::id.eq(id))
      .filter(screened_ip::local_site_id.eq(local_site_id))
      .first(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)
  }

  pub async fn list_for_site(
    pool: &mut DbPool<'_>,
    local_site_id: LocalSiteId,
    filter: Option<IpNet>,
    limit: i64,
  ) -> LemmyResult<Vec<Self>> {
    let conn = &mut get_conn(pool).await?;
    let mut query = screened_ip::table
      .filter(screened_ip::local_site_id.eq(local_site_id))
      .select(Self::as_select())
      .limit(limit)
      .into_boxed();
    if let Some(filter) = filter {
      query = query.filter(sql::<Bool>("screened_ip.ip_address && ").bind::<Cidr, _>(filter));
    }
    query
      .order(screened_ip::match_count.desc())
      .then_order_by(screened_ip::last_match_at.desc())
      .load(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)
  }

  pub async fn create_in_conn(
    conn: &mut AsyncPgConnection,
    form: &ScreenedIpInsertForm,
  ) -> LemmyResult<Self> {
    insert_into(screened_ip::table)
      .values(form)
      .get_result(conn)
      .await
      .with_lemmy_type(LemmyErrorType::CouldntCreate)
  }

  pub async fn update_in_conn(
    conn: &mut AsyncPgConnection,
    id: i32,
    local_site_id: LocalSiteId,
    form: &ScreenedIpUpdateForm,
  ) -> LemmyResult<Self> {
    diesel::update(
      screened_ip::table
        .filter(screened_ip::id.eq(id))
        .filter(screened_ip::local_site_id.eq(local_site_id)),
    )
    .set(form)
    .get_result(conn)
    .await
    .with_lemmy_type(LemmyErrorType::CouldntUpdate)
  }

  pub async fn delete_in_conn(
    conn: &mut AsyncPgConnection,
    id: i32,
    local_site_id: LocalSiteId,
  ) -> LemmyResult<usize> {
    diesel::delete(
      screened_ip::table
        .filter(screened_ip::id.eq(id))
        .filter(screened_ip::local_site_id.eq(local_site_id)),
    )
    .execute(conn)
    .await
    .with_lemmy_type(LemmyErrorType::Deleted)
  }

  pub async fn decision(
    pool: &mut DbPool<'_>,
    local_site_id: LocalSiteId,
    ip: IpAddr,
  ) -> LemmyResult<Option<Self>> {
    let conn = &mut get_conn(pool).await?;
    screened_ip::table
      .filter(screened_ip::local_site_id.eq(local_site_id))
      .filter(sql::<Bool>("screened_ip.ip_address >>= ").bind::<Inet, _>(IpNet::from(ip)))
      .order(sql::<Integer>("masklen(screened_ip.ip_address)").desc())
      .first(conn)
      .await
      .optional()
      .map_err(Into::into)
  }

  pub async fn is_blocked(
    pool: &mut DbPool<'_>,
    local_site_id: LocalSiteId,
    ip: IpAddr,
  ) -> LemmyResult<bool> {
    let Some(rule) = Self::decision(pool, local_site_id, ip).await? else {
      return Ok(false);
    };
    if matches!(
      rule.action,
      ScreenedIpAction::Block | ScreenedIpAction::Allow
    ) {
      Self::record_match(pool, rule.id).await?;
    }
    Ok(rule.action == ScreenedIpAction::Block)
  }

  pub async fn is_admin_allowed(
    pool: &mut DbPool<'_>,
    local_site_id: LocalSiteId,
    ip: IpAddr,
  ) -> LemmyResult<bool> {
    let Some(rule) = Self::decision(pool, local_site_id, ip).await? else {
      return Ok(false);
    };
    if rule.action == ScreenedIpAction::AllowAdmin {
      Self::record_match(pool, rule.id).await?;
    }
    Ok(rule.action == ScreenedIpAction::AllowAdmin)
  }

  pub async fn count_allow_admin(
    pool: &mut DbPool<'_>,
    local_site_id: LocalSiteId,
    exclude_id: Option<i32>,
  ) -> LemmyResult<i64> {
    let conn = &mut get_conn(pool).await?;
    let mut query = screened_ip::table
      .filter(screened_ip::local_site_id.eq(local_site_id))
      .filter(screened_ip::action.eq(ScreenedIpAction::AllowAdmin))
      .into_boxed();
    if let Some(exclude_id) = exclude_id {
      query = query.filter(screened_ip::id.ne(exclude_id));
    }
    query
      .count()
      .get_result::<i64>(conn)
      .await
      .map_err(Into::into)
  }

  pub async fn exists(
    pool: &mut DbPool<'_>,
    local_site_id: LocalSiteId,
    ip: IpNet,
    action: ScreenedIpAction,
    exclude_id: Option<i32>,
  ) -> LemmyResult<bool> {
    let conn = &mut get_conn(pool).await?;
    let mut query = screened_ip::table
      .filter(screened_ip::local_site_id.eq(local_site_id))
      .filter(screened_ip::ip_address.eq(ip))
      .filter(screened_ip::action.eq(action))
      .into_boxed();
    if let Some(exclude_id) = exclude_id {
      query = query.filter(screened_ip::id.ne(exclude_id));
    }
    select(exists(query))
      .get_result::<bool>(conn)
      .await
      .map_err(Into::into)
  }

  pub async fn record_match(pool: &mut DbPool<'_>, id: i32) -> LemmyResult<()> {
    let conn = &mut get_conn(pool).await?;
    diesel::update(screened_ip::table.find(id))
      .set((
        screened_ip::match_count.eq(screened_ip::match_count + 1),
        screened_ip::last_match_at.eq(Some(OffsetDateTime::now_utc())),
      ))
      .execute(conn)
      .await
      .with_lemmy_type(LemmyErrorType::CouldntUpdate)?;
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::test_data::TestData;
  use lemmy_db_schema_file::enums::ScreenedIpAction;
  use lemmy_diesel_utils::connection::build_db_pool_for_tests;
  use lemmy_utils::error::LemmyResult;
  use pretty_assertions::assert_eq;
  use serial_test::serial;

  #[tokio::test]
  #[serial]
  async fn matches_longest_prefix_and_counts_matches() -> LemmyResult<()> {
    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();
    let data = TestData::create(pool).await?;
    let conn = &mut get_conn(pool).await?;
    let block = ScreenedIp::create_in_conn(
      conn,
      &ScreenedIpInsertForm {
        local_site_id: data.local_site.id,
        ip_address: "203.0.113.0/24".parse()?,
        action: ScreenedIpAction::Block,
      },
    )
    .await?;
    ScreenedIp::create_in_conn(
      conn,
      &ScreenedIpInsertForm {
        local_site_id: data.local_site.id,
        ip_address: "203.0.113.7/32".parse()?,
        action: ScreenedIpAction::Allow,
      },
    )
    .await?;
    ScreenedIp::create_in_conn(
      conn,
      &ScreenedIpInsertForm {
        local_site_id: data.local_site.id,
        ip_address: "198.51.100.0/24".parse()?,
        action: ScreenedIpAction::AllowAdmin,
      },
    )
    .await?;

    let allowed = ScreenedIp::decision(pool, data.local_site.id, "203.0.113.7".parse()?).await?;
    assert_eq!(
      Some(ScreenedIpAction::Allow),
      allowed.map(|rule| rule.action)
    );
    let blocked = ScreenedIp::decision(pool, data.local_site.id, "203.0.113.8".parse()?).await?;
    assert_eq!(
      Some(ScreenedIpAction::Block),
      blocked.map(|rule| rule.action)
    );
    assert!(!ScreenedIp::is_blocked(pool, data.local_site.id, "203.0.113.7".parse()?).await?);
    assert!(ScreenedIp::is_blocked(pool, data.local_site.id, "203.0.113.8".parse()?).await?);
    assert!(ScreenedIp::is_admin_allowed(pool, data.local_site.id, "198.51.100.5".parse()?).await?);
    assert!(!ScreenedIp::is_admin_allowed(pool, data.local_site.id, "203.0.113.7".parse()?).await?);
    assert_eq!(
      1,
      ScreenedIp::count_allow_admin(pool, data.local_site.id, None).await?
    );
    let listed = ScreenedIp::list_for_site(
      pool,
      data.local_site.id,
      Some("203.0.113.0/24".parse()?),
      10,
    )
    .await?;
    assert_eq!(2, listed.len());
    assert_eq!(
      Some(ScreenedIpAction::Block),
      listed.get(0).map(|rule| rule.action)
    );
    let matches = ScreenedIp::read_for_site(pool, block.id, data.local_site.id).await?;
    assert!(matches.match_count >= 1);

    data.delete(pool).await
  }
}
