use activitypub_federation::config::Data;
use lemmy_api_utils::{
  context::LemmyContext,
  send_activity::{ActivityChannel, SendActivityData},
  utils::{check_community_deleted_removed, check_community_not_banned},
};
use lemmy_db_schema::{
  impls::presence::community_site_exists,
  source::community::{Community, CommunityActions, CommunityFollowerForm},
  traits::Followable,
};
use lemmy_db_schema_file::enums::CommunityFollowerState;
use lemmy_db_views_community_moderator::{CommunityModeratorView, CommunityPersonBanView};
use lemmy_db_views_local_user::LocalUserView;
use lemmy_utils::error::{LemmyErrorType, LemmyResult};

pub mod add_mod;
pub mod ban;
pub mod block;
pub mod follow;
pub mod invitation;
pub mod multi_community_follow;
pub mod pending_follows;
pub mod random;
pub mod tag;
pub mod transfer;
pub mod update_notifications;

pub(super) async fn do_follow_community(
  community: Community,
  local_user_view: &LocalUserView,
  follow: bool,
  context: &Data<LemmyContext>,
) -> LemmyResult<()> {
  let person_id = local_user_view.person.id;
  let local_site_id = local_user_view.local_user.local_site_id;
  if !community_site_exists(&mut context.pool(), local_site_id, community.id).await? {
    return Err(LemmyErrorType::NotFound.into());
  }
  check_community_not_banned(
    &mut context.pool(),
    local_site_id,
    community.id,
  )
  .await?;
  if follow {
    // Only run these checks for local community, in case of remote community the local
    // state may be outdated. Can't use check_community_user_action() here as it only allows
    // actions from existing followers for private community (so following would be impossible).
    if community.local {
      check_community_deleted_removed(&community)?;
      CommunityPersonBanView::check(&mut context.pool(), person_id, community.id).await?;
      if CommunityActions::is_accepted_follower(&mut context.pool(), community.id, person_id)
        .await?
      {
        return Ok(());
      }
      if community.join_policy == "closed" {
        return Err(lemmy_utils::error::LemmyErrorType::NotFound.into());
      }
    }

    // Mods and local admins can already view private communities without approval, so we can also
    // approve their follow requests automatically.
    let is_mod = CommunityModeratorView::check_is_community_moderator(
      &mut context.pool(),
      community.id,
      person_id,
    )
    .await
    .is_ok();
    let is_local_admin =
      local_user_view.local_user.admin && local_user_view.person.local && community.local;
    let approval_required = community.requires_follower_approval() && !is_mod && !is_local_admin;

    let follow_state = if approval_required {
      // Private communities require manual approval
      CommunityFollowerState::ApprovalRequired
    } else if community.local {
      // Local follow is accepted immediately
      CommunityFollowerState::Accepted
    } else {
      // remote follow needs to be federated first
      CommunityFollowerState::Pending
    };
    let form = CommunityFollowerForm::new(community.id, person_id, follow_state);

    // Write to db
    CommunityActions::follow_preserving_accepted(&mut context.pool(), &form).await?;
  } else {
    CommunityActions::unfollow(&mut context.pool(), person_id, community.id).await?;
  }

  // If community is remote, send the federated follow. Otherwise, notify remote mods of follow
  // request
  if !community.local {
    ActivityChannel::submit_activity(
      SendActivityData::FollowCommunity(community, local_user_view.person.clone(), follow),
      context,
    )?;
  } else {
    ActivityChannel::submit_activity(
      SendActivityData::NotifyCommunityMods(community, local_user_view.person.clone(), follow),
      context,
    )?;
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use lemmy_db_schema::{
    source::{
      community::{CommunityInsertForm, CommunityUpdateForm},
      local_user::{LocalUser, LocalUserInsertForm},
      person::{Person, PersonInsertForm},
    },
    test_data::TestData,
  };
  use lemmy_diesel_utils::traits::Crud;
  use serial_test::serial;

  #[tokio::test]
  #[serial]
  async fn existing_members_survive_join_policy_changes() -> LemmyResult<()> {
    let base = LemmyContext::init_test_context().await;
    let data = TestData::create(&mut base.pool()).await?;
    let context = LemmyContext::with_test_tenant(&base, data.local_site.id).await?;
    LocalUser::create(
      &mut context.pool(),
      &LocalUserInsertForm {
        local_site_id: data.local_site.id,
        ..LocalUserInsertForm::test_form(data.person.id)
      },
      vec![],
    )
    .await?;
    let user =
      LocalUserView::read_person_for_site(&mut context.pool(), data.person.id, data.local_site.id)
        .await?;
    let community = Community::create(
      &mut context.pool(),
      &CommunityInsertForm {
        local: Some(true),
        origin_local_site_id: Some(data.local_site.id),
        ..CommunityInsertForm::new(data.instance.id, "join_policy_test".into(), "key".into())
      },
    )
    .await?;
    do_follow_community(community.clone(), &user, true, &context).await?;
    // Simulate approval completing after a new follow has chosen its pending state.
    let stale_request = CommunityFollowerForm::new(
      community.id,
      user.person.id,
      CommunityFollowerState::ApprovalRequired,
    );
    let actions =
      CommunityActions::follow_preserving_accepted(&mut context.pool(), &stale_request).await?;
    assert_eq!(actions.follow_state, Some(CommunityFollowerState::Accepted));
    for policy in ["approval", "closed"] {
      let updated = Community::update(
        &mut context.pool(),
        community.id,
        &CommunityUpdateForm {
          join_policy: Some(policy.into()),
          ..Default::default()
        },
      )
      .await?;
      do_follow_community(updated, &user, true, &context).await?;
      assert_eq!(
        CommunityActions::read(&mut context.pool(), community.id, user.person.id)
          .await?
          .follow_state,
        Some(CommunityFollowerState::Accepted)
      );
    }
    Community::delete(&mut context.pool(), community.id).await?;
    data.delete(&mut context.pool()).await?;
    Ok(())
  }

  #[tokio::test]
  #[serial]
  async fn local_join_policy_matrix() -> LemmyResult<()> {
    let base = LemmyContext::init_test_context().await;
    let data = TestData::create(&mut base.pool()).await?;
    let context = LemmyContext::with_test_tenant(&base, data.local_site.id).await?;
    let community = Community::create(
      &mut context.pool(),
      &CommunityInsertForm {
        local: Some(true),
        origin_local_site_id: Some(data.local_site.id),
        ..CommunityInsertForm::new(data.instance.id, "join_matrix".into(), "key".into())
      },
    )
    .await?;
    let community_id = community.id;
    for (index, policy, expected) in [
      ("open", "open", Some(CommunityFollowerState::Accepted)),
      (
        "approval",
        "approval",
        Some(CommunityFollowerState::ApprovalRequired),
      ),
      ("closed", "closed", None),
    ] {
      let person = Person::create(
        &mut context.pool(),
        &PersonInsertForm::test_form(data.instance.id, index),
      )
      .await?;
      LocalUser::create(
        &mut context.pool(),
        &LocalUserInsertForm {
          local_site_id: data.local_site.id,
          ..LocalUserInsertForm::test_form(person.id)
        },
        vec![],
      )
      .await?;
      let user =
        LocalUserView::read_person_for_site(&mut context.pool(), person.id, data.local_site.id)
          .await?;
      let community = Community::update(
        &mut context.pool(),
        community.id,
        &CommunityUpdateForm {
          join_policy: Some(policy.into()),
          ..Default::default()
        },
      )
      .await?;
      let result = do_follow_community(community, &user, true, &context).await;
      match expected {
        Some(state) => {
          result?;
          assert_eq!(
            CommunityActions::read(&mut context.pool(), community_id, person.id)
              .await?
              .follow_state,
            Some(state)
          );
        }
        None => assert!(result.is_err()),
      }
    }
    Community::delete(&mut context.pool(), community.id).await?;
    data.delete(&mut context.pool()).await?;
    Ok(())
  }
}
