use crate::PendingFollowerView;
use diesel::{
  BoolExpressionMethods, ExpressionMethods, JoinOnDsl, NullableExpressionMethods, QueryDsl,
  dsl::{count, exists, sql},
  pg::sql_types::Array,
  select,
  sql_types::Integer,
};
use diesel_async::RunQueryDsl;
use i_love_jesus::SortDirection;
use lemmy_db_schema::{
  source::{
    community::{Community, CommunityActions, community_actions_keys as key},
    person::Person,
  },
  utils::{limit_fetch, queries::selects::person1_select},
};
use lemmy_db_schema_file::{
  InstanceId, PersonId, aliases,
  enums::CommunityFollowerState,
  newtypes::{CommunityId, LocalSiteId},
  schema::{community, community_actions, local_user, person},
};
use lemmy_diesel_utils::{
  connection::{DbPool, get_conn},
  pagination::{
    CursorData, PagedResponse, PaginationCursor, PaginationCursorConversion, paginate_response,
  },
};
use lemmy_utils::error::{LemmyErrorExt, LemmyErrorType, LemmyResult};
use std::collections::HashMap;

diesel::alias!(community_actions as follower_community_actions: FollowerCommunityActions);

impl PendingFollowerView {
  #[diesel::dsl::auto_type(no_type_alias)]
  fn joins() -> _ {
    let follower_community_actions_join = follower_community_actions
      .on(community::id.eq(follower_community_actions.field(community_actions::community_id)));
    let follower_id = aliases::person1.field(person::id);
    let follower_join = aliases::person1.on(
      follower_community_actions
        .field(community_actions::person_id)
        .eq(follower_id)
        .and(
          follower_community_actions
            .field(community_actions::followed_at)
            .is_not_null(),
        )
        .and(community::id.eq(follower_community_actions.field(community_actions::community_id))),
    );
    let person_join = person::table.on(community_actions::person_id.eq(person::id));

    community_actions::table
      .inner_join(community::table)
      .inner_join(person_join)
      .inner_join(follower_community_actions_join)
      .inner_join(follower_join)
  }

  pub async fn list_approval_required(
    pool: &mut DbPool<'_>,
    mod_id: PersonId,
    local_site_id: LocalSiteId,
    all_communities: bool,
    unread_only: bool,
    page_cursor: Option<PaginationCursor>,
    limit: Option<i64>,
  ) -> LemmyResult<PagedResponse<PendingFollowerView>> {
    let limit = limit_fetch(limit, None)?;

    let mut query = Self::joins()
      .filter(community_actions::became_moderator_at.is_not_null())
      .filter(
        follower_community_actions
          .field(community_actions::became_moderator_at)
          .is_null(),
      )
      .filter(community::join_policy.eq("approval"))
      .select((
        person1_select(),
        community::all_columns,
        follower_community_actions
          .field(community_actions::follow_state)
          .nullable(),
      ))
      .limit(limit)
      .into_boxed();

    // if param is false, only return items for communities where user is a mod
    if all_communities {
      query = query.filter(community::origin_local_site_id.eq(local_site_id));
    } else {
      query = query.filter(person::id.eq(mod_id));
    }

    if unread_only {
      query = query.filter(
        follower_community_actions
          .field(community_actions::follow_state)
          .eq(CommunityFollowerState::ApprovalRequired),
      );
    }

    // Sorting by published
    let paginated_query = Self::paginate(query, &page_cursor, SortDirection::Asc, pool)
      .await?
      .then_order_by(key::followed_at);

    let conn = &mut get_conn(pool).await?;
    let mut res: Vec<_> = paginated_query
      .load::<(Person, Community, Option<CommunityFollowerState>)>(conn)
      .await?
      .into_iter()
      .map(|(person, community, follow_state)| PendingFollowerView {
        person,
        community,
        is_new_instance: true,
        follow_state,
      })
      .collect();

    // For all returned communities, get the list of approved follower instances
    // TODO: This should be merged into the main query above as a subquery
    let community_ids: Vec<_> = res.iter().map(|r| r.community.id).collect();
    let approved_follower_instances: HashMap<_, _> = community_actions::table
      .inner_join(person::table.on(community_actions::person_id.eq(person::id)))
      .filter(community_actions::community_id.eq_any(community_ids))
      .filter(community_actions::follow_state.eq(CommunityFollowerState::Accepted))
      .group_by(community_actions::community_id)
      .select((
        community_actions::community_id,
        sql::<Array<Integer>>("array_agg(distinct person.instance_id) instance_ids"),
      ))
      .load::<(CommunityId, Vec<InstanceId>)>(conn)
      .await?
      .into_iter()
      .collect();

    // Check if there is already an approved follower from the same instance. If not, frontends
    // should show a warning because a malicious admin could leak private community data.
    for r in &mut res {
      let instance_ids = approved_follower_instances.get(&r.community.id);
      if let Some(instance_ids) = instance_ids
        && instance_ids.contains(&r.person.instance_id)
      {
        r.is_new_instance = false;
      }
    }
    paginate_response(res, limit, page_cursor)
  }

  pub async fn count_approval_required(
    pool: &mut DbPool<'_>,
    mod_id: PersonId,
  ) -> LemmyResult<i64> {
    let conn = &mut get_conn(pool).await?;
    Self::joins()
      .filter(community_actions::became_moderator_at.is_not_null())
      .filter(community::join_policy.eq("approval"))
      .filter(person::id.eq(mod_id))
      .filter(
        follower_community_actions
          .field(community_actions::became_moderator_at)
          .is_null(),
      )
      .filter(
        follower_community_actions
          .field(community_actions::follow_state)
          .eq(CommunityFollowerState::ApprovalRequired),
      )
      .select(count(community_actions::community_id))
      .first::<i64>(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)
  }
  pub async fn check_private_community_action(
    pool: &mut DbPool<'_>,
    from_person_id: PersonId,
    community: &Community,
  ) -> LemmyResult<()> {
    if community.access_policy != "private" {
      return Ok(());
    }
    let conn = &mut get_conn(pool).await?;
    select(exists(
      community_actions::table
        .filter(community_actions::community_id.eq(community.id))
        .filter(community_actions::person_id.eq(from_person_id))
        .filter(
          community_actions::follow_state
            .eq(CommunityFollowerState::Accepted)
            .or(community_actions::became_moderator_at.is_not_null()),
        ),
    ))
    .get_result::<bool>(conn)
    .await?
    .then_some(())
    .ok_or(LemmyErrorType::NotFound.into())
  }

  pub async fn check_private_community_actor_access(
    pool: &mut DbPool<'_>,
    person_id: PersonId,
    community: &Community,
  ) -> LemmyResult<()> {
    if community.access_policy != "private" {
      return Ok(());
    }
    let conn = &mut get_conn(pool).await?;
    let is_accepted = select(exists(
      community_actions::table
        .filter(community_actions::community_id.eq(community.id))
        .filter(community_actions::person_id.eq(person_id))
        .filter(
          community_actions::follow_state
            .eq(CommunityFollowerState::Accepted)
            .or(community_actions::became_moderator_at.is_not_null()),
        ),
    ))
    .get_result::<bool>(conn)
    .await?;
    let is_admin = select(exists(
      local_user::table
        .filter(local_user::person_id.eq(person_id))
        .filter(local_user::local_site_id.nullable().eq(community.origin_local_site_id))
        .filter(local_user::admin.eq(true)),
    ))
    .get_result::<bool>(conn)
    .await?;
    if is_accepted || is_admin {
      Ok(())
    } else {
      Err(LemmyErrorType::NotFound.into())
    }
  }
  pub async fn check_has_followers_from_instance(
    community_id: CommunityId,
    instance_id: InstanceId,
    pool: &mut DbPool<'_>,
  ) -> LemmyResult<()> {
    let conn = &mut get_conn(pool).await?;
    select(exists(
      Self::joins()
        .filter(community::access_policy.eq("private"))
        .filter(community_actions::community_id.eq(community_id))
        .filter(aliases::person1.field(person::instance_id).eq(instance_id))
        .filter(community_actions::follow_state.eq(CommunityFollowerState::Accepted)),
    ))
    .get_result::<bool>(conn)
    .await?
    .then_some(())
    .ok_or(LemmyErrorType::NotFound.into())
  }
}

impl PaginationCursorConversion for PendingFollowerView {
  type PaginatedType = CommunityActions;

  fn to_cursor(&self) -> CursorData {
    // This needs a person and community
    CursorData::new_multi([self.person.id.0, self.community.id.0])
  }
  async fn from_cursor(
    data: CursorData,
    pool: &mut DbPool<'_>,
  ) -> LemmyResult<Self::PaginatedType> {
    let [person_id, community_id] = data.multi()?;
    CommunityActions::read(pool, CommunityId(community_id), PersonId(person_id)).await
  }
}

#[cfg(test)]
#[expect(clippy::indexing_slicing)]
mod tests {
  use super::*;
  use crate::PendingFollowerView;
  use lemmy_db_schema::{
    assert_length,
    test_data::TestData,
    source::{
      community::{
        Community, CommunityActions, CommunityFollowerForm, CommunityInsertForm,
        CommunityModeratorForm,
      },
      instance::Instance,
      local_user::{LocalUser, LocalUserInsertForm},
      person::{Person, PersonInsertForm},
    },
    traits::Followable,
  };
  use lemmy_db_schema_file::enums::{CommunityFollowerState, CommunityVisibility};
  use lemmy_diesel_utils::{connection::build_db_pool_for_tests, traits::Crud};
  use serial_test::serial;

  #[tokio::test]
  #[serial]
  async fn test_has_followers_from_instance() -> LemmyResult<()> {
    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();

    // insert local community
    let local_instance = Instance::read_or_create(pool, "my_domain.tld").await?;
    let community_form = CommunityInsertForm {
      visibility: Some(CommunityVisibility::Private),
      ..CommunityInsertForm::new(
        local_instance.id,
        "test_community_3".to_string(),
        "pubkey".to_string(),
      )
    };
    let community = Community::create(pool, &community_form).await?;

    // insert remote user
    let remote_instance = Instance::read_or_create(pool, "other_domain.tld").await?;
    let person_form =
      PersonInsertForm::new("name".to_string(), "pubkey".to_string(), remote_instance.id);
    let person = Person::create(pool, &person_form).await?;

    // community has no follower from remote instance, returns error
    let has_followers = PendingFollowerView::check_has_followers_from_instance(
      community.id,
      remote_instance.id,
      pool,
    )
    .await;
    assert!(has_followers.is_err());

    // insert unapproved follower
    let mut follower_form = CommunityFollowerForm::new(
      community.id,
      person.id,
      CommunityFollowerState::ApprovalRequired,
    );
    CommunityActions::follow(pool, &follower_form).await?;

    // still returns error
    let has_followers = PendingFollowerView::check_has_followers_from_instance(
      community.id,
      remote_instance.id,
      pool,
    )
    .await;
    assert!(has_followers.is_err());

    // mark follower as accepted
    follower_form.follow_state = CommunityFollowerState::Accepted;
    CommunityActions::follow(pool, &follower_form).await?;

    // now returns ok
    let has_followers = PendingFollowerView::check_has_followers_from_instance(
      community.id,
      remote_instance.id,
      pool,
    )
    .await;
    assert!(has_followers.is_ok());

    Instance::delete(pool, local_instance.id).await?;
    Instance::delete(pool, remote_instance.id).await?;
    Ok(())
  }

  #[tokio::test]
  #[serial]
  async fn test_pending_followers() -> LemmyResult<()> {
    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();
    let site = lemmy_db_schema::test_data::TestData::create(pool).await?;

    // insert local community
    let local_instance = Instance::read_or_create(pool, "my_domain.tld").await?;
    let community_form = CommunityInsertForm {
      visibility: Some(CommunityVisibility::Private),
      origin_local_site_id: Some(site.local_site.id),
      ..CommunityInsertForm::new(
        local_instance.id,
        "test_community_3".to_string(),
        "pubkey".to_string(),
      )
    };
    let community = Community::create(pool, &community_form).await?;

    // insert local mod
    let mod_form =
      PersonInsertForm::new("name".to_string(), "pubkey".to_string(), local_instance.id);
    let mod_ = Person::create(pool, &mod_form).await?;

    let moderator_form = CommunityModeratorForm::new(community.id, mod_.id);
    CommunityActions::join(pool, &moderator_form).await?;

    // insert remote user
    let remote_instance = Instance::read_or_create(pool, "other_domain.tld").await?;
    let person_form =
      PersonInsertForm::new("name".to_string(), "pubkey".to_string(), remote_instance.id);
    let person = Person::create(pool, &person_form).await?;

    // check that counts are initially 0
    let count = PendingFollowerView::count_approval_required(pool, mod_.id).await?;
    assert_eq!(0, count);
    let list = PendingFollowerView::list_approval_required(
      pool,
      mod_.id,
      LocalSiteId(1),
      false,
      true,
      None,
      None,
    )
    .await?;
    assert_length!(0, list);

    // user is not allowed to post
    let posting_allowed =
      PendingFollowerView::check_private_community_action(pool, person.id, &community).await;
    assert!(posting_allowed.is_err());

    // send follow request
    let follower_form = CommunityFollowerForm::new(
      community.id,
      person.id,
      CommunityFollowerState::ApprovalRequired,
    );
    CommunityActions::follow(pool, &follower_form).await?;

    // now there should be a pending follow
    let count = PendingFollowerView::count_approval_required(pool, mod_.id).await?;
    assert_eq!(1, count);
    let site_list = PendingFollowerView::list_approval_required(
      pool,
      mod_.id,
      site.local_site.id,
      true,
      true,
      None,
      None,
    )
    .await?;
    assert_eq!(site_list.items.len(), 1);
    let other_site_list = PendingFollowerView::list_approval_required(
      pool,
      mod_.id,
      LocalSiteId(-1),
      true,
      true,
      None,
      None,
    )
    .await?;
    assert!(other_site_list.items.is_empty());
    let list = PendingFollowerView::list_approval_required(
      pool,
      mod_.id,
      LocalSiteId(1),
      false,
      true,
      None,
      None,
    )
    .await?;
    assert_length!(1, list);
    assert_eq!(person.id, list[0].person.id);
    assert_eq!(community.id, list[0].community.id);
    assert_eq!(
      Some(CommunityFollowerState::ApprovalRequired),
      list[0].follow_state
    );
    assert!(list[0].is_new_instance);

    // approve the follow
    CommunityActions::follow_accepted(pool, community.id, person.id).await?;

    // now the user can post
    let posting_allowed =
      PendingFollowerView::check_private_community_action(pool, person.id, &community).await;
    assert!(posting_allowed.is_ok());

    // check counts again
    let count = PendingFollowerView::count_approval_required(pool, mod_.id).await?;
    assert_eq!(0, count);
    let list = PendingFollowerView::list_approval_required(
      pool,
      mod_.id,
      LocalSiteId(1),
      false,
      true,
      None,
      None,
    )
    .await?;
    assert_length!(0, list);
    let list_all = PendingFollowerView::list_approval_required(
      pool,
      mod_.id,
      LocalSiteId(1),
      false,
      false,
      None,
      None,
    )
    .await?;
    assert_length!(1, list_all);
    assert_eq!(person.id, list_all[0].person.id);
    assert_eq!(community.id, list_all[0].community.id);

    // Add new moderator with pending follow request. This is excluded from approval-required
    // list and count, because mods can view content without approval.
    CommunityActions::join(pool, &CommunityModeratorForm::new(community.id, person.id)).await?;
    CommunityActions::approve_private_community_follower(
      pool,
      community.id,
      person.id,
      mod_.id,
      CommunityFollowerState::ApprovalRequired,
    )
    .await?;
    let count = PendingFollowerView::count_approval_required(pool, mod_.id).await?;
    assert_eq!(0, count);
    let list = PendingFollowerView::list_approval_required(
      pool,
      mod_.id,
      LocalSiteId(1),
      false,
      true,
      None,
      None,
    )
    .await?;
    assert_length!(0, list);

    assert_eq!(
      Some(CommunityFollowerState::Accepted),
      list_all[0].follow_state
    );
    assert!(!list_all[0].is_new_instance);

    Instance::delete(pool, local_instance.id).await?;
    Instance::delete(pool, remote_instance.id).await?;
    Ok(())
  }

  #[tokio::test]
  #[serial]
  async fn private_actor_access_checks_the_user_not_only_the_instance() -> LemmyResult<()> {
    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();
    let data = TestData::create(pool).await?;
    let community = Community::create(
      pool,
      &CommunityInsertForm {
        visibility: Some(CommunityVisibility::Private),
        origin_local_site_id: Some(data.local_site.id),
        ..CommunityInsertForm::new(data.instance.id, "private_actor_access".into(), "key".into())
      },
    )
    .await?;

    let remote_instance = Instance::read_or_create(pool, "private-actor-remote.example").await?;
    let follower = Person::create(
      pool,
      &PersonInsertForm::test_form(remote_instance.id, "private_follower"),
    )
    .await?;
    let stranger = Person::create(
      pool,
      &PersonInsertForm::test_form(remote_instance.id, "private_stranger"),
    )
    .await?;
    CommunityActions::follow(
      pool,
      &CommunityFollowerForm::new(community.id, follower.id, CommunityFollowerState::Accepted),
    )
    .await?;
    assert!(
      PendingFollowerView::check_private_community_actor_access(pool, follower.id, &community)
        .await
        .is_ok()
    );
    assert!(
      PendingFollowerView::check_private_community_actor_access(pool, stranger.id, &community)
        .await
        .is_err()
    );

    let admin_person = Person::create(
      pool,
      &PersonInsertForm {
        origin_local_site_id: Some(data.local_site.id),
        ..PersonInsertForm::test_form(data.instance.id, "private_actor_admin")
      },
    )
    .await?;
    LocalUser::create(
      pool,
      &LocalUserInsertForm {
        local_site_id: data.local_site.id,
        admin: Some(true),
        ..LocalUserInsertForm::test_form(admin_person.id)
      },
      vec![],
    )
    .await?;
    assert!(
      PendingFollowerView::check_private_community_actor_access(pool, admin_person.id, &community)
        .await
        .is_ok()
    );

    assert!(
      PendingFollowerView::check_has_followers_from_instance(
        community.id,
        remote_instance.id,
        pool
      )
      .await
      .is_ok()
    );

    let no_follower_instance =
      Instance::read_or_create(pool, "private-actor-no-follower.example").await?;
    assert!(
      PendingFollowerView::check_has_followers_from_instance(
        community.id,
        no_follower_instance.id,
        pool
      )
      .await
      .is_err()
    );

    Instance::delete(pool, no_follower_instance.id).await?;
    Instance::delete(pool, remote_instance.id).await?;
    data.delete(pool).await
  }
}
