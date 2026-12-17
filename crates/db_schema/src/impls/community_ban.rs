use crate::source::community_ban::{CommunityBan, CommunityBanForm};
use diesel::{
  BoolExpressionMethods, ExpressionMethods, NullableExpressionMethods, QueryDsl,
  dsl::{exists, insert_into},
};
use diesel_async::RunQueryDsl;
use lemmy_db_schema_file::{
  newtypes::{CommunityId, LocalSiteId},
  schema::community_ban,
};
use lemmy_diesel_utils::{
  connection::{DbPool, get_conn},
  utils::now,
};
use lemmy_utils::error::{LemmyErrorExt, LemmyErrorType, LemmyResult};

impl CommunityBan {
  pub async fn ban(pool: &mut DbPool<'_>, form: &CommunityBanForm) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    insert_into(community_ban::table)
      .values(form)
      .on_conflict((community_ban::local_site_id, community_ban::community_id))
      .do_update()
      .set(community_ban::updated_at.eq(now().nullable()))
      .get_result::<Self>(conn)
      .await
      .with_lemmy_type(LemmyErrorType::CouldntCreate)
  }

  pub async fn unban(
    pool: &mut DbPool<'_>,
    local_site_id: LocalSiteId,
    community_id: CommunityId,
  ) -> LemmyResult<usize> {
    let conn = &mut get_conn(pool).await?;
    diesel::delete(
      community_ban::table.filter(
        community_ban::local_site_id
          .eq(local_site_id)
          .and(community_ban::community_id.eq(community_id)),
      ),
    )
    .execute(conn)
    .await
    .with_lemmy_type(LemmyErrorType::Deleted)
  }

  pub async fn is_banned_for_site(
    pool: &mut DbPool<'_>,
    local_site_id: LocalSiteId,
    community_id: CommunityId,
  ) -> LemmyResult<bool> {
    let conn = &mut get_conn(pool).await?;
    diesel::select(exists(
      community_ban::table
        .filter(community_ban::local_site_id.eq(local_site_id))
        .filter(community_ban::community_id.eq(community_id)),
    ))
    .get_result(conn)
    .await
    .with_lemmy_type(LemmyErrorType::NotFound)
  }

  pub async fn is_banned_for_community(
    pool: &mut DbPool<'_>,
    community_id: CommunityId,
  ) -> LemmyResult<bool> {
    let conn = &mut get_conn(pool).await?;
    diesel::select(exists(
      community_ban::table.filter(community_ban::community_id.eq(community_id)),
    ))
    .get_result(conn)
    .await
    .with_lemmy_type(LemmyErrorType::NotFound)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{
    impls::presence::ensure_community_site,
    source::{
      community::{Community, CommunityInsertForm},
      instance::Instance,
      local_site::{LocalSite, LocalSiteInsertForm},
      person::{Person, PersonInsertForm},
      site::{Site, SiteUpsertForm},
    },
    test_data::TestData,
  };
  use chrono::Utc;
  use lemmy_db_schema_file::schema::community_site;
  use lemmy_diesel_utils::{connection::build_db_pool_for_tests, traits::Crud};
  use serial_test::serial;

  #[tokio::test]
  #[serial]
  async fn community_bans_are_site_scoped_and_reversible() -> LemmyResult<()> {
    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();
    let data = TestData::create(pool).await?;
    let unique = Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let community = Community::create(
      pool,
      &CommunityInsertForm {
        local: Some(false),
        ..CommunityInsertForm::new(
          data.instance.id,
          format!("banned_community_{unique}"),
          "key".into(),
        )
      },
    )
    .await?;

    let second_instance =
      Instance::read_or_create(pool, &format!("ban-second-{unique}.example")).await?;
    let second_site = Site::create(
      pool,
      &SiteUpsertForm::new("second_ban_site".into(), second_instance.id),
    )
    .await?;
    let second_system = Person::create(
      pool,
      &PersonInsertForm::test_form(second_instance.id, &format!("ban_system_{unique}")),
    )
    .await?;
    let second_local_site = LocalSite::create(
      pool,
      &LocalSiteInsertForm::new(
        second_site.id,
        second_system.id,
        second_instance.domain.clone(),
      ),
    )
    .await?;

    let form = CommunityBanForm::new(data.local_site.id, community.id);
    let first = CommunityBan::ban(pool, &form).await?;
    assert_eq!(first.local_site_id, data.local_site.id);
    assert!(CommunityBan::is_banned_for_site(pool, data.local_site.id, community.id).await?);
    assert!(!CommunityBan::is_banned_for_site(pool, second_local_site.id, community.id).await?);
    assert!(CommunityBan::is_banned_for_community(pool, community.id).await?);

    CommunityBan::ban(pool, &form).await?;
    assert!(CommunityBan::is_banned_for_site(pool, data.local_site.id, community.id).await?);

    ensure_community_site(pool, data.local_site.id, community.id).await?;
    {
      let conn = &mut get_conn(pool).await?;
      diesel::delete(community_site::table.find((data.local_site.id, community.id)))
        .execute(conn)
        .await?;
    }
    ensure_community_site(pool, data.local_site.id, community.id).await?;
    assert!(CommunityBan::is_banned_for_site(pool, data.local_site.id, community.id).await?);

    assert_eq!(
      CommunityBan::unban(pool, data.local_site.id, community.id).await?,
      1
    );
    assert!(!CommunityBan::is_banned_for_site(pool, data.local_site.id, community.id).await?);
    assert!(!CommunityBan::is_banned_for_community(pool, community.id).await?);

    Instance::delete(pool, second_instance.id).await?;
    data.delete(pool).await
  }
}
