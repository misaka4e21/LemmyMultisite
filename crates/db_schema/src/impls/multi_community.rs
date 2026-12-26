use crate::{
  diesel::{BoolExpressionMethods, OptionalExtension, PgExpressionMethods, SelectableHelper},
  impls::presence::{default_local_site_id, ensure_multi_community_site},
  source::{
    community::Community,
    media::MediaReference,
    multi_community::{
      MultiCommunity, MultiCommunityEntry, MultiCommunityEntryForm, MultiCommunityFollow,
      MultiCommunityFollowForm, MultiCommunityInsertForm, MultiCommunityUpdateForm,
      MultiCommunityUpsertForm,
    },
  },
  traits::ApubActor,
  utils::format_actor_url,
};
use diesel::{
  ExpressionMethods, QueryDsl,
  dsl::{delete, exists, insert_into, not},
  select, update,
};
use diesel_async::{AsyncConnection, RunQueryDsl};
use lemmy_db_schema_file::{
  PersonId,
  newtypes::{CommunityId, LocalSiteId, MultiCommunityId},
  schema::{
    community, instance, multi_community, multi_community_entry, multi_community_follow, person,
  },
};
use lemmy_diesel_utils::{
  connection::{DbPool, get_conn},
  dburl::DbUrl,
  traits::Crud,
  utils::functions::lower,
};
use lemmy_utils::{
  error::{LemmyError, LemmyErrorExt, LemmyErrorType, LemmyResult},
  settings::structs::Settings,
};
use url::Url;

const MULTI_COMMUNITY_ENTRY_LIMIT: i8 = 50;

impl Crud for MultiCommunity {
  type InsertForm = MultiCommunityInsertForm;
  type UpdateForm = MultiCommunityUpdateForm;
  type IdType = MultiCommunityId;

  async fn create(pool: &mut DbPool<'_>, form: &Self::InsertForm) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    conn
      .transaction::<Self, LemmyError, _>(async |conn| {
        let multi = insert_into(multi_community::table)
          .values(form)
          .get_result::<Self>(conn)
          .await
          .with_lemmy_type(LemmyErrorType::CouldntCreate)?;
        if form.local.unwrap_or(true) {
          let local_site_id = match form.origin_local_site_id {
            Some(local_site_id) => Some(local_site_id),
            None => default_local_site_id(&mut conn.into()).await?,
          };
          if let Some(local_site_id) = local_site_id {
            ensure_multi_community_site(&mut conn.into(), local_site_id, multi.id).await?;
          }
        }
        Ok(multi)
      })
      .await
  }

  async fn update(
    pool: &mut DbPool<'_>,
    id: MultiCommunityId,
    form: &Self::UpdateForm,
  ) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;

    conn
      .transaction::<Self, LemmyError, _>(async |conn| {
        let updated = update(multi_community::table.find(id))
          .set(form)
          .get_result::<Self>(conn)
          .await
          .with_lemmy_type(LemmyErrorType::CouldntUpdate)?;
        MediaReference::sync_multi_community_all_sites(&mut conn.into(), id).await?;
        Ok(updated)
      })
      .await
  }
}

impl MultiCommunity {
  pub async fn upsert(pool: &mut DbPool<'_>, form: &MultiCommunityUpsertForm) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;

    conn
      .transaction::<Self, LemmyError, _>(async |conn| {
        let updated = insert_into(multi_community::table)
          .values(form)
          .on_conflict(multi_community::ap_id)
          .do_update()
          .set(form)
          .get_result::<Self>(conn)
          .await
          .with_lemmy_type(LemmyErrorType::CouldntUpdate)?;
        MediaReference::sync_multi_community_all_sites(&mut conn.into(), updated.id).await?;
        Ok(updated)
      })
      .await
  }

  pub async fn follow(
    pool: &mut DbPool<'_>,
    form: &MultiCommunityFollowForm,
  ) -> LemmyResult<MultiCommunityFollow> {
    let conn = &mut get_conn(pool).await?;

    insert_into(multi_community_follow::table)
      .values(form)
      .on_conflict((
        multi_community_follow::multi_community_id,
        multi_community_follow::person_id,
      ))
      .do_update()
      .set(form)
      .get_result(conn)
      .await
      .with_lemmy_type(LemmyErrorType::CouldntUpdate)
  }

  pub async fn unfollow(
    pool: &mut DbPool<'_>,
    person_id: PersonId,
    multi_community_id: MultiCommunityId,
  ) -> LemmyResult<()> {
    let conn = &mut get_conn(pool).await?;

    delete(
      multi_community_follow::table
        .filter(multi_community_follow::multi_community_id.eq(multi_community_id))
        .filter(multi_community_follow::person_id.eq(person_id)),
    )
    .execute(conn)
    .await?;

    Ok(())
  }

  pub async fn follower_inboxes(
    pool: &mut DbPool<'_>,
    multi_community_id: MultiCommunityId,
  ) -> LemmyResult<Vec<DbUrl>> {
    let conn = &mut get_conn(pool).await?;

    multi_community_follow::table
      .inner_join(person::table)
      .filter(multi_community_follow::multi_community_id.eq(multi_community_id))
      .select(person::inbox_url)
      .distinct()
      .get_results(conn)
      .await
      .optional()?
      .ok_or(LemmyErrorType::NotFound.into())
  }

  /// Should be called in a transaction together with update() or upsert()
  pub async fn update_entries(
    pool: &mut DbPool<'_>,
    id: MultiCommunityId,
    new_communities: &Vec<CommunityId>,
  ) -> LemmyResult<(Vec<Community>, Vec<Community>, bool)> {
    let conn = &mut get_conn(pool).await?;
    if new_communities.len() >= usize::try_from(MULTI_COMMUNITY_ENTRY_LIMIT)? {
      return Err(LemmyErrorType::MultiCommunityEntryLimitReached.into());
    }

    let removed: Vec<CommunityId> = delete(
      multi_community_entry::table
        .filter(multi_community_entry::multi_community_id.eq(id))
        .filter(multi_community_entry::community_id.ne_all(new_communities)),
    )
    .returning(multi_community_entry::community_id)
    .get_results::<CommunityId>(conn)
    .await?;

    let removed: Vec<Community> = community::table
      .filter(community::id.eq_any(removed))
      .filter(not(community::local))
      .get_results(conn)
      .await?;

    let forms = new_communities
      .iter()
      .map(|community_id| MultiCommunityEntryForm {
        multi_community_id: id,
        community_id: *community_id,
      })
      .collect::<Vec<_>>();

    let added: Vec<_> = insert_into(multi_community_entry::table)
      .values(forms)
      .on_conflict_do_nothing()
      .returning(multi_community_entry::community_id)
      .get_results::<CommunityId>(conn)
      .await?;

    let added: Vec<Community> = community::table
      .filter(community::id.eq_any(added))
      .filter(not(community::local))
      .get_results(conn)
      .await?;

    // check if any local user follows the multi-comm
    let has_local_followers: bool = select(exists(
      multi_community_follow::table
        .inner_join(person::table)
        .inner_join(multi_community::table)
        .filter(person::local),
    ))
    .get_result(conn)
    .await?;

    Ok((added, removed, has_local_followers))
  }

  pub async fn read_community_ap_ids(
    pool: &mut DbPool<'_>,
    multi_name: &str,
  ) -> LemmyResult<Vec<DbUrl>> {
    let conn = &mut get_conn(pool).await?;

    multi_community::table
      .inner_join(multi_community_entry::table.inner_join(community::table))
      .filter(
        community::removed
          .or(community::deleted)
          .is_distinct_from(true),
      )
      .filter(community::directory_visible.eq(true))
      .filter(community::federated.eq(true))
      .filter(community::require_login.eq(false))
      .filter(multi_community::name.eq(multi_name))
      .select(community::ap_id)
      .get_results(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)
  }
}

impl ApubActor for MultiCommunity {
  async fn read_from_apub_id(
    pool: &mut DbPool<'_>,
    object_id: &DbUrl,
  ) -> LemmyResult<Option<Self>> {
    let conn = &mut get_conn(pool).await?;
    multi_community::table
      .filter(lower(multi_community::ap_id).eq(object_id.to_lowercase()))
      .first(conn)
      .await
      .optional()
      .with_lemmy_type(LemmyErrorType::NotFound)
  }

  async fn read_from_name(
    pool: &mut DbPool<'_>,
    name: &str,
    domain: Option<&str>,
    local_site_id: Option<LocalSiteId>,
    include_deleted: bool,
  ) -> LemmyResult<Option<Self>> {
    let conn = &mut get_conn(pool).await?;
    let mut q = multi_community::table
      .inner_join(instance::table)
      .filter(lower(multi_community::name).eq(name.to_lowercase()))
      .select(MultiCommunity::as_select())
      .into_boxed();
    if !include_deleted {
      q = q.filter(multi_community::deleted.eq(false))
    }
    if let Some(domain) = domain {
      q = q.filter(lower(instance::domain).eq(domain.to_lowercase()))
    } else if let Some(local_site_id) = local_site_id {
      q = q.filter(multi_community::origin_local_site_id.eq(local_site_id))
    } else {
      q = q.filter(multi_community::local.eq(true))
    }
    q.first(conn)
      .await
      .optional()
      .with_lemmy_type(LemmyErrorType::NotFound)
  }

  fn actor_url(&self, settings: &Settings) -> LemmyResult<Url> {
    let domain = self
      .ap_id
      .inner()
      .domain()
      .ok_or(LemmyErrorType::NotFound)?;

    format_actor_url(&self.name, domain, 'm', settings)
  }

  fn generate_local_actor_url(name: &str, protocol_and_hostname: &str) -> LemmyResult<DbUrl> {
    Ok(Url::parse(&format!("{protocol_and_hostname}/m/{name}"))?.into())
  }
}

impl MultiCommunityEntry {
  pub async fn create(pool: &mut DbPool<'_>, form: &MultiCommunityEntryForm) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;

    insert_into(multi_community_entry::table)
      .values(form)
      .get_result(conn)
      .await
      .with_lemmy_type(LemmyErrorType::CouldntCreate)
  }

  pub async fn delete(pool: &mut DbPool<'_>, form: &MultiCommunityEntryForm) -> LemmyResult<usize> {
    let conn = &mut get_conn(pool).await?;

    delete(
      multi_community_entry::table
        .filter(multi_community_entry::multi_community_id.eq(form.multi_community_id))
        .filter(multi_community_entry::community_id.eq(form.community_id)),
    )
    .execute(conn)
    .await
    .with_lemmy_type(LemmyErrorType::Deleted)
  }

  /// Make sure you aren't trying to insert more communities than the entry limit allows.
  pub async fn check_entry_limit(
    pool: &mut DbPool<'_>,
    multi_community_id: MultiCommunityId,
  ) -> LemmyResult<()> {
    let conn = &mut get_conn(pool).await?;

    let count: i64 = multi_community_entry::table
      .filter(multi_community_entry::multi_community_id.eq(multi_community_id))
      .count()
      .get_result(conn)
      .await?;

    if count >= MULTI_COMMUNITY_ENTRY_LIMIT.into() {
      Err(LemmyErrorType::MultiCommunityEntryLimitReached.into())
    } else {
      Ok(())
    }
  }

  pub async fn community_used_in_multiple(
    pool: &mut DbPool<'_>,
    form: &MultiCommunityEntryForm,
  ) -> LemmyResult<bool> {
    let conn = &mut get_conn(pool).await?;

    select(exists(
      multi_community_entry::table
        .filter(multi_community_entry::multi_community_id.ne(form.multi_community_id))
        .filter(multi_community_entry::community_id.eq(form.community_id)),
    ))
    .get_result(conn)
    .await
    .with_lemmy_type(LemmyErrorType::NotFound)
  }

  pub async fn list_community_ids(
    pool: &mut DbPool<'_>,
    id: MultiCommunityId,
  ) -> LemmyResult<Vec<CommunityId>> {
    let conn = &mut get_conn(pool).await?;

    multi_community_entry::table
      .filter(multi_community_entry::multi_community_id.eq(id))
      .select(multi_community_entry::community_id)
      .get_results(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::source::{
    community::{Community, CommunityInsertForm},
    instance::Instance,
    multi_community::{MultiCommunity, MultiCommunityInsertForm},
    person::{Person, PersonInsertForm},
  };
  use lemmy_db_schema_file::enums::CommunityFollowerState;
  use lemmy_diesel_utils::{connection::build_db_pool_for_tests, traits::Crud};
  use lemmy_utils::error::LemmyResult;
  use pretty_assertions::assert_eq;
  use serial_test::serial;

  struct Data {
    multi: MultiCommunity,
    instance: Instance,
    community: Community,
    person: Person,
  }

  async fn setup(pool: &mut DbPool<'_>) -> LemmyResult<Data> {
    let instance = Instance::read_or_create(pool, "my_domain.tld").await?;

    let form = PersonInsertForm::test_form(instance.id, "bobby");
    let person = Person::create(pool, &form).await?;

    let form = CommunityInsertForm::new(instance.id, "TIL".into(), "pubkey".to_string());
    let community = Community::create(pool, &form).await?;

    let form =
      MultiCommunityInsertForm::new(person.id, instance.id, "multi".to_string(), String::new());
    let multi = MultiCommunity::create(pool, &form).await?;
    assert_eq!(form.creator_id, multi.creator_id);
    assert_eq!(form.name, multi.name);

    Ok(Data {
      multi,
      instance,
      community,
      person,
    })
  }

  #[tokio::test]
  #[serial]
  async fn test_counts() -> LemmyResult<()> {
    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();
    let data = setup(pool).await?;

    // Make sure there are no counts in the current multi.
    assert_eq!(0, data.multi.subscribers);
    assert_eq!(0, data.multi.subscribers_local);
    assert_eq!(0, data.multi.communities);

    // Insert a community entry
    let entry_form = MultiCommunityEntryForm {
      multi_community_id: data.multi.id,
      community_id: data.community.id,
    };
    MultiCommunityEntry::create(pool, &entry_form).await?;

    let after_entry_insert = MultiCommunity::read(pool, data.multi.id).await?;
    assert_eq!(1, after_entry_insert.communities);

    MultiCommunityEntry::delete(pool, &entry_form).await?;
    let after_entry_delete = MultiCommunity::read(pool, data.multi.id).await?;
    assert_eq!(0, after_entry_delete.communities);

    let pending_follow_form = MultiCommunityFollowForm {
      multi_community_id: data.multi.id,
      person_id: data.person.id,
      follow_state: CommunityFollowerState::Pending,
    };
    MultiCommunity::follow(pool, &pending_follow_form).await?;
    let after_pending_follow = MultiCommunity::read(pool, data.multi.id).await?;
    // Should be 0, since its a pending follow, not approved
    assert_eq!(0, after_pending_follow.subscribers);
    assert_eq!(0, after_pending_follow.subscribers_local);

    // Unfollow (deletes the row), the count should not decrement
    MultiCommunity::unfollow(pool, data.person.id, data.multi.id).await?;
    let after_unfollow = MultiCommunity::read(pool, data.multi.id).await?;
    assert_eq!(0, after_unfollow.subscribers);
    assert_eq!(0, after_unfollow.subscribers_local);

    let accepted_follow_form = MultiCommunityFollowForm {
      multi_community_id: data.multi.id,
      person_id: data.person.id,
      follow_state: CommunityFollowerState::Accepted,
    };
    MultiCommunity::follow(pool, &accepted_follow_form).await?;
    let after_accepted_follow = MultiCommunity::read(pool, data.multi.id).await?;
    assert_eq!(1, after_accepted_follow.subscribers);
    assert_eq!(1, after_accepted_follow.subscribers_local);

    Instance::delete(pool, data.instance.id).await?;

    Ok(())
  }

  #[tokio::test]
  #[serial]
  async fn test_multi_community_apub() -> LemmyResult<()> {
    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();
    let data = setup(pool).await?;

    let multi_read_apub_empty =
      MultiCommunity::read_community_ap_ids(pool, &data.multi.name).await?;
    assert!(multi_read_apub_empty.is_empty());

    let multi_entries = vec![data.community.id];
    MultiCommunity::update_entries(pool, data.multi.id, &multi_entries).await?;

    let multi_read_apub = MultiCommunity::read_community_ap_ids(pool, &data.multi.name).await?;
    assert_eq!(vec![data.community.ap_id], multi_read_apub);

    Instance::delete(pool, data.instance.id).await?;

    Ok(())
  }
}
