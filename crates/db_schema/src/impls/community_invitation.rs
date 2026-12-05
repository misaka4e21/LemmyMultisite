use crate::source::community_invitation::{CommunityInvitation, CommunityInvitationInsertForm};
use chrono::Utc;
use diesel::{ExpressionMethods, QueryDsl, SelectableHelper, dsl::exists, insert_into};
use diesel_async::RunQueryDsl;
use lemmy_db_schema_file::{
  PersonId,
  newtypes::{CommunityInvitationId, LocalSiteId},
  schema::{community, community_invitation, community_site},
};
use lemmy_diesel_utils::connection::{DbPool, get_conn};
use lemmy_diesel_utils::dburl::DbUrl;
use lemmy_utils::error::{LemmyErrorExt, LemmyErrorType, LemmyResult};

impl CommunityInvitation {
  pub async fn create(
    pool: &mut DbPool<'_>,
    form: &CommunityInvitationInsertForm,
  ) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    insert_into(community_invitation::table)
      .values(form)
      .returning(Self::as_returning())
      .get_result(conn)
      .await
      .with_lemmy_type(LemmyErrorType::CouldntCreate)
  }

  pub async fn read_for_recipient(
    pool: &mut DbPool<'_>,
    id: CommunityInvitationId,
    recipient_id: PersonId,
  ) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    community_invitation::table
      .filter(community_invitation::id.eq(id))
      .filter(community_invitation::recipient_id.eq(recipient_id))
      .select(Self::as_select())
      .first(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)
  }

  pub async fn read_pending_for_recipient(
    pool: &mut DbPool<'_>,
    community_id: lemmy_db_schema_file::newtypes::CommunityId,
    recipient_id: PersonId,
  ) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    community_invitation::table
      .filter(community_invitation::community_id.eq(community_id))
      .filter(community_invitation::recipient_id.eq(recipient_id))
      .filter(community_invitation::status.eq("pending"))
      .select(Self::as_select())
      .first(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)
  }

  pub async fn read_for_community_recipient(
    pool: &mut DbPool<'_>,
    community_id: lemmy_db_schema_file::newtypes::CommunityId,
    recipient_id: PersonId,
  ) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    community_invitation::table
      .filter(community_invitation::community_id.eq(community_id))
      .filter(community_invitation::recipient_id.eq(recipient_id))
      .order(community_invitation::published_at.desc())
      .select(Self::as_select())
      .first(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)
  }

  pub async fn set_status(
    pool: &mut DbPool<'_>,
    id: CommunityInvitationId,
    status: &'static str,
  ) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    diesel::update(community_invitation::table.find(id))
      .set((
        community_invitation::status.eq(status),
        community_invitation::updated_at.eq(Some(Utc::now())),
      ))
      .returning(Self::as_returning())
      .get_result(conn)
      .await
      .with_lemmy_type(LemmyErrorType::CouldntUpdate)
  }

  pub async fn set_activity_id(
    pool: &mut DbPool<'_>,
    id: CommunityInvitationId,
    activity_id: DbUrl,
  ) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    diesel::update(community_invitation::table.find(id))
      .set(community_invitation::activity_id.eq(activity_id))
      .returning(Self::as_returning())
      .get_result(conn)
      .await
      .with_lemmy_type(LemmyErrorType::CouldntUpdate)
  }

  pub async fn list_pending(
    pool: &mut DbPool<'_>,
    recipient_id: PersonId,
    local_site_id: LocalSiteId,
  ) -> LemmyResult<Vec<Self>> {
    let conn = &mut get_conn(pool).await?;
    community_invitation::table
      .inner_join(community::table)
      .filter(community_invitation::recipient_id.eq(recipient_id))
      .filter(community_invitation::status.eq("pending"))
      .filter(exists(
        community_site::table
          .filter(community_site::community_id.eq(community::id))
          .filter(community_site::local_site_id.eq(local_site_id))
          .filter(community_site::removed.eq(false)),
      ))
      .order(community_invitation::published_at.desc())
      .select(Self::as_select())
      .load(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)
  }

  pub async fn count_pending(
    pool: &mut DbPool<'_>,
    recipient_id: PersonId,
    local_site_id: LocalSiteId,
  ) -> LemmyResult<i64> {
    let conn = &mut get_conn(pool).await?;
    community_invitation::table
      .inner_join(community::table)
      .filter(community_invitation::recipient_id.eq(recipient_id))
      .filter(community_invitation::status.eq("pending"))
      .filter(exists(
        community_site::table
          .filter(community_site::community_id.eq(community::id))
          .filter(community_site::local_site_id.eq(local_site_id))
          .filter(community_site::removed.eq(false)),
      ))
      .count()
      .get_result(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::source::{
    community::{Community, CommunityInsertForm},
    local_user::{LocalUser, LocalUserInsertForm, LocalUserUpdateForm},
  };
  use crate::test_data::TestData;
  use lemmy_db_schema_file::schema::local_user;
  use lemmy_diesel_utils::{connection::build_db_pool_for_tests, traits::Crud};
  use serial_test::serial;

  #[tokio::test]
  #[serial]
  async fn invitations_are_unique_while_pending() -> LemmyResult<()> {
    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();
    let data = TestData::create(pool).await?;
    let person = &data.person;
    let user = LocalUser::create(
      pool,
      &LocalUserInsertForm {
        local_site_id: data.local_site.id,
        ..LocalUserInsertForm::test_form(person.id)
      },
      vec![],
    )
    .await?;
    assert_eq!(user.community_invitation_preference, "invitation_only");
    let community = Community::create(
      pool,
      &CommunityInsertForm {
        local: Some(true),
        origin_local_site_id: Some(user.local_site_id),
        ..CommunityInsertForm::new(data.instance.id, "invite_community".into(), "key".into())
      },
    )
    .await?;
    let form = CommunityInvitationInsertForm {
      community_id: community.id,
      recipient_id: person.id,
      issuer_id: Some(person.id),
      activity_id: None,
    };
    let invitation = CommunityInvitation::create(pool, &form).await?;
    assert_eq!(invitation.status, "pending");
    assert!(CommunityInvitation::create(pool, &form).await.is_err());
    assert_eq!(
      CommunityInvitation::list_pending(pool, person.id, user.local_site_id)
        .await?
        .len(),
      1
    );
    assert_eq!(
      CommunityInvitation::read_for_recipient(pool, invitation.id, person.id).await?,
      invitation
    );
    LocalUser::update(
      pool,
      user.id,
      &LocalUserUpdateForm {
        community_invitation_preference: Some("reject_all".into()),
        ..Default::default()
      },
    )
    .await?;
    let conn = &mut get_conn(pool).await?;
    let preference = local_user::table
      .find(user.id)
      .select(local_user::community_invitation_preference)
      .first::<String>(conn)
      .await?;
    assert_eq!(preference, "reject_all");
    diesel::update(community_invitation::table.find(invitation.id))
      .set(community_invitation::status.eq("accepted"))
      .execute(conn)
      .await?;
    let accepted = CommunityInvitation::read_for_recipient(pool, invitation.id, person.id).await?;
    assert_eq!(accepted.status, "accepted");
    assert!(
      CommunityInvitation::list_pending(pool, person.id, user.local_site_id)
        .await?
        .is_empty()
    );
    let new_invitation = CommunityInvitation::create(pool, &form).await?;
    assert_ne!(new_invitation.id, invitation.id);
    Community::delete(pool, community.id).await?;
    data.delete(pool).await?;
    Ok(())
  }
}
