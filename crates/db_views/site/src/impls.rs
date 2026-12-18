use crate::{
  FederatedInstanceView, SiteView,
  api::{GetFederatedInstances, GetFederatedInstancesKind, UserSettingsBackup},
};
use diesel::{
  BoolExpressionMethods, ExpressionMethods, JoinOnDsl, NullableExpressionMethods,
  OptionalExtension, PgTextExpressionMethods, QueryDsl, SelectableHelper, dsl::count_star,
};
use diesel_async::RunQueryDsl;
use i_love_jesus::SortDirection;
use lemmy_db_schema::{
  source::{
    actor_language::LocalUserLanguage,
    instance::{Instance, instance_keys as key},
    keyword_block::LocalUserKeywordBlock,
    language::Language,
    local_site::LocalSite,
    local_user::LocalUser,
    person::Person,
  },
  utils::limit_fetch,
};
use lemmy_db_schema_file::{
  InstanceId,
  newtypes::LocalSiteId,
  schema::{
    federation_allowlist, federation_blocklist, federation_queue_state,
    installation_instance_denylist, instance, local_site, local_site_rate_limit, site,
  },
};
use lemmy_db_views_local_user::LocalUserView;
use lemmy_diesel_utils::{
  connection::{DbPool, get_conn},
  pagination::{CursorData, PagedResponse, PaginationCursorConversion, paginate_response},
  traits::Crud,
  utils::{functions::lower, fuzzy_search, now},
};
use lemmy_utils::{
  CACHE_DURATION_LONG, cache_duration,
  error::{LemmyErrorExt, LemmyErrorType, LemmyResult},
};
use moka::future::Cache;
use std::{collections::HashMap, sync::LazyLock};

impl SiteView {
  fn by_id_cache() -> &'static Cache<LocalSiteId, SiteView> {
    static CACHE: LazyLock<Cache<LocalSiteId, SiteView>> = LazyLock::new(|| {
      Cache::builder()
        .max_capacity(1000)
        .time_to_live(cache_duration(CACHE_DURATION_LONG))
        .build()
    });
    &CACHE
  }

  pub async fn invalidate(local_site_id: LocalSiteId) {
    Self::by_id_cache().invalidate(&local_site_id).await;
  }

  pub async fn invalidate_all() {
    Self::by_id_cache().invalidate_all();
  }

  pub async fn read_by_hostname(pool: &mut DbPool<'_>, hostname: &str) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    site::table
      .inner_join(local_site::table)
      .inner_join(instance::table)
      .inner_join(
        local_site_rate_limit::table.on(local_site::id.eq(local_site_rate_limit::local_site_id)),
      )
      .filter(lower(local_site::hostname).eq(hostname.to_lowercase()))
      .filter(local_site::disabled.eq(false))
      .select(Self::as_select())
      .first(conn)
      .await
      .optional()?
      .ok_or(LemmyErrorType::LocalSiteNotSetup.into())
  }

  pub async fn read_by_id(pool: &mut DbPool<'_>, local_site_id: LocalSiteId) -> LemmyResult<Self> {
    if let Some(site_view) = Self::by_id_cache().get(&local_site_id).await {
      return Ok(site_view);
    }
    let conn = &mut get_conn(pool).await?;
    let site_view = site::table
      .inner_join(local_site::table)
      .inner_join(instance::table)
      .inner_join(
        local_site_rate_limit::table.on(local_site::id.eq(local_site_rate_limit::local_site_id)),
      )
      .filter(local_site::id.eq(local_site_id))
      .select(Self::as_select())
      .first(conn)
      .await
      .optional()?
      .ok_or(LemmyErrorType::LocalSiteNotSetup)?;
    Self::by_id_cache()
      .insert(local_site_id, site_view.clone())
      .await;
    Ok(site_view)
  }

  pub async fn read_all(pool: &mut DbPool<'_>) -> LemmyResult<Vec<Self>> {
    let conn = &mut get_conn(pool).await?;
    site::table
      .inner_join(local_site::table)
      .inner_join(instance::table)
      .inner_join(
        local_site_rate_limit::table.on(local_site::id.eq(local_site_rate_limit::local_site_id)),
      )
      .select(Self::as_select())
      .load(conn)
      .await
      .map_err(Into::into)
  }

  pub async fn read_all_enabled(pool: &mut DbPool<'_>) -> LemmyResult<Vec<Self>> {
    let conn = &mut get_conn(pool).await?;
    site::table
      .inner_join(local_site::table)
      .inner_join(instance::table)
      .inner_join(
        local_site_rate_limit::table.on(local_site::id.eq(local_site_rate_limit::local_site_id)),
      )
      .filter(local_site::disabled.eq(false))
      .select(Self::as_select())
      .load(conn)
      .await
      .map_err(Into::into)
  }

  /// A special site bot user, solely made for following non-local communities for
  /// multi-communities.
  pub async fn read_system_account(
    pool: &mut DbPool<'_>,
    local_site: &LocalSite,
  ) -> LemmyResult<Person> {
    Person::read(pool, local_site.system_account).await
  }
}

pub async fn user_backup_list_to_user_settings_backup(
  local_user_view: LocalUserView,
  pool: &mut DbPool<'_>,
) -> LemmyResult<UserSettingsBackup> {
  let lists = LocalUser::export_backup(pool, local_user_view.person.id).await?;
  let blocking_keywords = LocalUserKeywordBlock::read(pool, local_user_view.local_user.id).await?;
  let discussion_languages = LocalUserLanguage::read(pool, local_user_view.local_user.id).await?;

  let all_languages: HashMap<_, _> = Language::read_all(pool)
    .await?
    .into_iter()
    .map(|l| (l.id, l.code))
    .collect();
  let discussion_languages = discussion_languages
    .iter()
    .flat_map(|d| all_languages.get(d).cloned())
    .collect();
  let vec_into = |vec: Vec<_>| vec.into_iter().map(Into::into).collect();
  Ok(UserSettingsBackup {
    display_name: local_user_view.person.display_name,
    bio: local_user_view.person.bio,
    avatar: local_user_view.person.avatar.map(Into::into),
    banner: local_user_view.person.banner.map(Into::into),
    matrix_id: local_user_view.person.matrix_user_id,
    bot_account: local_user_view.person.bot_account.into(),
    settings: Some(local_user_view.local_user),
    followed_communities: vec_into(lists.followed_communities),
    blocked_communities: vec_into(lists.blocked_communities),
    blocked_instances_communities: lists.blocked_instances_communities,
    blocked_instances_persons: lists.blocked_instances_persons,
    blocked_users: vec_into(lists.blocked_users),
    saved_posts: vec_into(lists.saved_posts),
    saved_comments: vec_into(lists.saved_comments),
    blocking_keywords,
    discussion_languages,
  })
}

impl FederatedInstanceView {
  #[diesel::dsl::auto_type(no_type_alias)]
  fn joins(local_site_id: LocalSiteId) -> _ {
    let current_time: diesel::dsl::AsExprOf<diesel::dsl::now, diesel::sql_types::Timestamptz> =
      now();
    instance::table
      // omit instance representing the local site
      .left_join(site::table.left_join(local_site::table))
      .filter(local_site::id.is_null())
      .left_join(
        federation_blocklist::table.on(
          federation_blocklist::instance_id
            .eq(instance::id)
            .and(federation_blocklist::local_site_id.eq(local_site_id)),
        ),
      )
      .left_join(
        federation_allowlist::table.on(
          federation_allowlist::instance_id
            .eq(instance::id)
            .and(federation_allowlist::local_site_id.eq(local_site_id)),
        ),
      )
      .left_join(
        federation_queue_state::table.on(
          federation_queue_state::instance_id
            .eq(instance::id)
            .and(federation_queue_state::local_site_id.eq(local_site_id)),
        ),
      )
      .left_join(
        installation_instance_denylist::table.on(
          installation_instance_denylist::domain
            .eq(lower(instance::domain))
            .and(
              installation_instance_denylist::expires_at
                .is_null()
                .or(installation_instance_denylist::expires_at.gt(current_time.nullable())),
            ),
        ),
      )
  }

  pub async fn count(pool: &mut DbPool<'_>, local_site_id: LocalSiteId) -> LemmyResult<i32> {
    let conn = &mut get_conn(pool).await?;
    let count = Self::joins(local_site_id)
      .filter(federation_blocklist::instance_id.is_null())
      .filter(installation_instance_denylist::id.is_null())
      .select(count_star())
      .first::<i64>(conn)
      .await?;
    Ok(i32::try_from(count)?)
  }

  pub async fn list(
    pool: &mut DbPool<'_>,
    data: GetFederatedInstances,
    local_site_id: LocalSiteId,
  ) -> LemmyResult<PagedResponse<Self>> {
    let limit = limit_fetch(data.limit, None)?;
    let mut query = Self::joins(local_site_id)
      .select(Self::as_select())
      .limit(limit)
      .into_boxed();

    if let Some(domain_filter) = &data.domain_filter {
      query = query.filter(instance::domain.ilike(fuzzy_search(domain_filter)))
    }

    query = match data.kind {
      GetFederatedInstancesKind::All => query,
      GetFederatedInstancesKind::Linked => query
        .filter(federation_blocklist::instance_id.is_null())
        .filter(installation_instance_denylist::id.is_null()),
      GetFederatedInstancesKind::Allowed => {
        query.filter(federation_allowlist::instance_id.is_not_null())
      }
      GetFederatedInstancesKind::Blocked => query.filter(
        federation_blocklist::instance_id
          .is_not_null()
          .or(installation_instance_denylist::id.is_not_null()),
      ),
    };

    let mut pq = Self::paginate(query, &data.page_cursor, SortDirection::Desc, pool).await?;

    // Show recently updated instances and those with valid metadata first
    pq = pq
      .then_order_by(key::updated_at)
      .then_order_by(key::software)
      .then_order_by(key::id);

    let conn = &mut get_conn(pool).await?;
    let res = pq
      .get_results(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)?;
    paginate_response(res, limit, data.page_cursor)
  }

  pub async fn read(
    pool: &mut DbPool<'_>,
    instance_id: InstanceId,
    local_site_id: LocalSiteId,
  ) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    Self::joins(local_site_id)
      .filter(instance::id.eq(instance_id))
      .select(Self::as_select())
      .get_result(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)
  }
}

impl PaginationCursorConversion for FederatedInstanceView {
  type PaginatedType = Instance;
  fn to_cursor(&self) -> CursorData {
    CursorData::new_id(self.instance.id.0)
  }

  async fn from_cursor(
    cursor: CursorData,
    pool: &mut DbPool<'_>,
  ) -> LemmyResult<Self::PaginatedType> {
    Instance::read(pool, InstanceId(cursor.id()?)).await
  }
}

#[cfg(test)]
#[expect(clippy::indexing_slicing)]
mod tests {
  use crate::{
    FederatedInstanceView, SiteView,
    api::{GetFederatedInstances, GetFederatedInstancesKind},
  };
  use lemmy_db_schema::{
    assert_length,
    source::{
      federation_allowlist::{FederationAllowList, FederationAllowListForm},
      federation_queue_state::FederationQueueState,
      installation_instance_denylist::{
        InstallationInstanceDenylist, InstallationInstanceDenylistInsertForm,
      },
      instance::Instance,
      local_site::{LocalSite, LocalSiteInsertForm},
      person::{Person, PersonInsertForm},
      site::{Site, SiteUpsertForm},
    },
  };
  use lemmy_diesel_utils::{connection::build_db_pool_for_tests, traits::Crud};
  use lemmy_utils::error::LemmyResult;
  use serial_test::serial;

  #[tokio::test]
  #[serial]
  async fn test_instance_list() -> LemmyResult<()> {
    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();

    // insert test data
    Instance::delete_all(pool).await?;
    let instance0 = Instance::read_or_create(pool, "example0.com").await?;
    let instance1 = Instance::read_or_create(pool, "example1.com").await?;
    let local_instance = Instance::read_or_create(pool, "local.example.com").await?;
    let local_site_form = SiteUpsertForm::new("Local".to_string(), local_instance.id);
    let local_site_site = Site::create(pool, &local_site_form).await?;
    let site_form = SiteUpsertForm::new("Example".to_string(), instance0.id);
    let site = Site::create(pool, &site_form).await?;
    let system = Person::create(
      pool,
      &PersonInsertForm::test_form(local_instance.id, "federated_site_system"),
    )
    .await?;
    let local_site = LocalSite::create(
      pool,
      &LocalSiteInsertForm::new(local_site_site.id, system.id, local_instance.domain.clone()),
    )
    .await?;
    let local_site_id = local_site.id;
    let form = FederationAllowListForm::new(instance0.id, local_site_id);
    let allow = FederationAllowList::allow(pool, &form).await?;
    let queue_state = FederationQueueState {
      instance_id: instance0.id,
      fail_count: 5,
      last_successful_id: None,
      last_successful_published_time_at: None,
      last_retry_at: None,
      local_site_id,
    };
    FederationQueueState::upsert(pool, &queue_state).await?;

    // run the query
    let data = GetFederatedInstances {
      domain_filter: None,
      kind: GetFederatedInstancesKind::Linked,
      page_cursor: None,
      limit: None,
    };
    let list = FederatedInstanceView::list(pool, data, local_site_id).await?;
    assert_length!(2, list);

    // compare first result
    let list0 = &list[1];
    assert_eq!(instance0.domain, list0.instance.domain);
    assert_eq!(Some(site), list0.site.clone());
    assert_eq!(
      Some(queue_state.fail_count),
      list0.queue_state.clone().map(|q| q.fail_count)
    );
    assert_eq!(Some(allow), list0.allowed);
    assert!(list0.blocked.is_none());

    // compare second result
    let list1 = &list[0];
    assert_eq!(instance1.domain, list1.instance.domain);
    assert!(list1.site.is_none());
    assert!(list1.queue_state.is_none());
    assert!(list1.allowed.is_none());
    assert!(list1.blocked.is_none());

    let denied = InstallationInstanceDenylist::create(
      pool,
      &InstallationInstanceDenylistInsertForm {
        domain: instance1.domain.clone(),
        reason: "test".to_string(),
        expires_at: None,
        created_by: None,
      },
    )
    .await?;
    let all = FederatedInstanceView::list(
      pool,
      GetFederatedInstances {
        domain_filter: None,
        kind: GetFederatedInstancesKind::All,
        page_cursor: None,
        limit: None,
      },
      local_site_id,
    )
    .await?;
    assert!(
      all
        .iter()
        .any(|view| view.instance.id == instance1.id && view.installation_denied.is_some())
    );
    let linked = FederatedInstanceView::list(
      pool,
      GetFederatedInstances {
        domain_filter: None,
        kind: GetFederatedInstancesKind::Linked,
        page_cursor: None,
        limit: None,
      },
      local_site_id,
    )
    .await?;
    assert_eq!(1, linked.items.len());
    assert!(linked.iter().all(|view| view.instance.id != instance1.id));
    let blocked = FederatedInstanceView::list(
      pool,
      GetFederatedInstances {
        domain_filter: None,
        kind: GetFederatedInstancesKind::Blocked,
        page_cursor: None,
        limit: None,
      },
      local_site_id,
    )
    .await?;
    assert!(
      blocked
        .iter()
        .any(|view| view.instance.id == instance1.id && view.installation_denied.is_some())
    );
    InstallationInstanceDenylist::delete(pool, denied.id).await?;

    Instance::delete_all(pool).await?;
    Ok(())
  }

  #[tokio::test]
  #[serial]
  async fn enabled_site_reader_skips_disabled_sites() -> LemmyResult<()> {
    use diesel::{ExpressionMethods, QueryDsl, dsl::update};
    use diesel_async::RunQueryDsl;
    use lemmy_db_schema::test_data::TestData;
    use lemmy_db_schema_file::schema::local_site;
    use lemmy_diesel_utils::connection::get_conn;

    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();
    let data = TestData::create(pool).await?;
    {
      let conn = &mut get_conn(pool).await?;
      update(local_site::table.find(data.local_site.id))
        .set(local_site::disabled.eq(true))
        .execute(conn)
        .await?;
    }
    SiteView::invalidate(data.local_site.id).await;
    assert!(
      SiteView::read_all(pool)
        .await?
        .iter()
        .any(|site| site.local_site.id == data.local_site.id)
    );
    assert!(
      !SiteView::read_all_enabled(pool)
        .await?
        .iter()
        .any(|site| site.local_site.id == data.local_site.id)
    );

    {
      let conn = &mut get_conn(pool).await?;
      update(local_site::table.find(data.local_site.id))
        .set(local_site::disabled.eq(false))
        .execute(conn)
        .await?;
    }
    assert!(
      SiteView::read_all_enabled(pool)
        .await?
        .iter()
        .any(|site| site.local_site.id == data.local_site.id)
    );
    data.delete(pool).await?;
    Ok(())
  }
}
