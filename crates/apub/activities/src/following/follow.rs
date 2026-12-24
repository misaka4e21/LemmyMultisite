use crate::{
  following::{ensure_local_object_matches_site, notify_remote_mods},
  generate_activity_id,
  protocol::following::{accept::AcceptFollow, follow::Follow},
  send_lemmy_activity,
};
use activitypub_federation::{
  config::Data,
  kinds::activity::FollowType,
  protocol::verification::verify_urls_match,
  traits::{Activity, Actor, Object},
};
use either::Either::*;
use lemmy_api_utils::{
  context::LemmyContext,
  utils::{check_community_deleted_removed, check_community_not_banned},
};
use lemmy_apub_objects::objects::{CommunityOrMulti, person::ApubPerson};
use lemmy_db_schema::{
  source::{
    activity::ActivitySendTargets,
    community::{Community, CommunityActions, CommunityFollowerForm},
    community_community_follow::CommunityCommunityFollow,
    instance::{Instance, InstanceActions},
    multi_community::{MultiCommunity, MultiCommunityFollowForm},
    person::{Person, PersonActions, PersonFollowerForm},
  },
  traits::Followable,
};
use lemmy_db_schema_file::enums::CommunityFollowerState;
use lemmy_db_views_community_moderator::{CommunityModeratorView, CommunityPersonBanView};
use lemmy_utils::error::{LemmyError, LemmyErrorType, LemmyResult, UntranslatedError};
use url::Url;

impl Follow {
  pub(in crate::following) fn new(
    actor: &ApubPerson,
    target: &CommunityOrMulti,
    context: &Data<LemmyContext>,
  ) -> LemmyResult<Follow> {
    Ok(Follow {
      actor: actor.id().clone().into(),
      object: target.id().clone().into(),
      to: Some([target.id().clone().into()]),
      kind: FollowType::Follow,
      id: generate_activity_id(FollowType::Follow, context)?,
    })
  }

  pub async fn send(
    actor: &ApubPerson,
    target: &CommunityOrMulti,
    context: &Data<LemmyContext>,
  ) -> LemmyResult<()> {
    let follow = Follow::new(actor, target, context)?;
    let inbox = ActivitySendTargets::to_inbox(target.shared_inbox_or_inbox());
    send_lemmy_activity(context, follow, actor, inbox, true).await
  }
}

#[async_trait::async_trait]
impl Activity for Follow {
  type DataType = LemmyContext;
  type Error = LemmyError;

  fn id(&self) -> &Url {
    &self.id
  }

  fn actor(&self) -> &Url {
    self.actor.inner()
  }

  async fn verify(&self, _context: &Data<LemmyContext>) -> LemmyResult<()> {
    if let Some(to) = &self.to {
      verify_urls_match(to[0].inner(), self.object.inner())?;
    }
    Ok(())
  }

  async fn receive(self, context: &Data<LemmyContext>) -> LemmyResult<()> {
    let actor = self.actor.dereference(context).await?;
    let object = self.object.dereference(context).await?;
    ensure_local_object_matches_site(&object, context)?;

    let object_local = match &object {
      Left(u) => u.local,
      Right(Left(c)) => c.local,
      Right(Right(m)) => m.local,
    };

    // We allow receiving follows to communities that are remote because this is how remote mods
    // get notified about follow requests (via receiving Announce/Follow)
    if let (Left(person), Right(Left(remote_community))) = (&actor, &object)
      && !remote_community.local
    {
      check_community_deleted_removed(remote_community)?;
      check_community_not_banned(
        &mut context.pool(),
        context.site_view()?.local_site.id,
        remote_community.id,
      )
      .await?;
      if !remote_community.can_federate() {
        return Err(LemmyErrorType::NotFound.into());
      }
      CommunityPersonBanView::check(&mut context.pool(), person.id, remote_community.id).await?;

      let follow_state = get_follow_state(remote_community, person, context).await?;
      let form = CommunityFollowerForm {
        follow_activity_id: Some(self.id.clone().into()),
        ..CommunityFollowerForm::new(remote_community.id, person.id, follow_state)
      };

      CommunityActions::follow_preserving_accepted(&mut context.pool(), &form).await?;
      return Ok(());
    } else if !object_local {
      return Err(UntranslatedError::InvalidFollow("Not a local object".to_string()).into());
    }

    // Handle remote community following a local community
    if let (Right(community), Right(Left(follower))) = (&actor, &object)
      && community.access_policy != "private"
      && follower.can_federate()
      && follower.join_policy == "open"
    {
      check_community_deleted_removed(community)?;
      CommunityCommunityFollow::follow(&mut context.pool(), community.id, follower.id).await?;
      AcceptFollow::send(self, context).await?;
      return Ok(());
    }

    let person = actor.left().ok_or(UntranslatedError::InvalidFollow(
      "Groups can only follow public groups".to_string(),
    ))?;
    InstanceActions::check_ban(&mut context.pool(), person.id, person.instance_id).await?;

    match object {
      Left(u) => {
        let form = PersonFollowerForm::new(u.id, person.id, false);
        PersonActions::follow(&mut context.pool(), &form).await?;
        AcceptFollow::send(self, context).await?;
      }
      Right(Left(c)) => {
        check_community_deleted_removed(&c)?;
        check_community_not_banned(
          &mut context.pool(),
          context.site_view()?.local_site.id,
          c.id,
        )
        .await?;
        CommunityPersonBanView::check(&mut context.pool(), person.id, c.id).await?;
        if !c.can_federate() {
          return Err(LemmyErrorType::NotFound.into());
        }
        if CommunityActions::is_accepted_follower(&mut context.pool(), c.id, person.id).await? {
          AcceptFollow::send(self, context).await?;
          return Ok(());
        }
        if c.join_policy == "closed" {
          return Err(LemmyErrorType::NotFound.into());
        }
        if c.access_policy == "private" {
          let instance = Instance::read(&mut context.pool(), person.instance_id).await?;
          if [Some("kbin"), Some("mbin")].contains(&instance.software.as_deref()) {
            // TODO: change this to a minimum version check once private communities are supported
            return Err(
              UntranslatedError::InvalidFollow("No private community support".to_string()).into(),
            );
          }
        }

        let follow_state = get_follow_state(&c, &person, context).await?;
        let form = CommunityFollowerForm {
          follow_activity_id: Some(self.id.clone().into()),
          ..CommunityFollowerForm::new(c.id, person.id, follow_state)
        };
        let actions =
          CommunityActions::follow_preserving_accepted(&mut context.pool(), &form).await?;
        if actions.follow_state == Some(CommunityFollowerState::Accepted) {
          AcceptFollow::send(self.clone(), context).await?;
        }
        notify_remote_mods(Left(self), &c, context).await?;
      }
      Right(Right(m)) => {
        let form = MultiCommunityFollowForm {
          multi_community_id: m.id,
          person_id: person.id,
          follow_state: CommunityFollowerState::Accepted,
        };

        MultiCommunity::follow(&mut context.pool(), &form).await?;
        AcceptFollow::send(self, context).await?;
      }
    }
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::match_outgoing_activities;
  use either::Either;
  use lemmy_api_utils::send_activity::SendActivityData;
  use lemmy_db_schema::{
    impls::presence::ensure_community_site,
    source::{
      activity::SentActivity,
      community::{Community, CommunityActions, CommunityInsertForm, CommunityUpdateForm},
      community_ban::{CommunityBan, CommunityBanForm},
      person::{Person, PersonInsertForm},
    },
    test_data::TestData,
  };
  use lemmy_diesel_utils::{connection::build_db_pool_for_tests, traits::Crud};
  use serial_test::serial;

  #[tokio::test]
  #[serial]
  async fn remote_join_policy_matrix() -> LemmyResult<()> {
    let pool = build_db_pool_for_tests();
    let mut db = (&pool).into();
    let data = TestData::create(&mut db).await?;
    let remote = TestData::create(&mut db).await?;
    let base = LemmyContext::init_test_context().await;
    let context = LemmyContext::with_test_tenant(&base, data.local_site.id).await?;
    let community = Community::create(
      &mut db,
      &CommunityInsertForm {
        local: Some(true),
        origin_local_site_id: Some(data.local_site.id),
        ..CommunityInsertForm::new(data.instance.id, "remote_join_matrix".into(), "key".into())
      },
    )
    .await?;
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
        &mut db,
        &PersonInsertForm {
          local: Some(false),
          origin_local_site_id: None,
          ..PersonInsertForm::test_form(remote.instance.id, index)
        },
      )
      .await?;
      let community = Community::update(
        &mut db,
        community.id,
        &CommunityUpdateForm {
          join_policy: Some(policy.into()),
          ..Default::default()
        },
      )
      .await?;
      let follow = Follow::new(
        &person.clone().into(),
        &Either::Left(community.clone().into()),
        &context,
      )?;
      let result = follow.receive(&context).await;
      match expected {
        Some(state) => {
          result?;
          assert_eq!(
            CommunityActions::read(&mut db, community.id, person.id)
              .await?
              .follow_state,
            Some(state)
          );
        }
        None => assert!(result.is_err()),
      }
    }
    let local_only_person = Person::create(
      &mut db,
      &PersonInsertForm {
        local: Some(false),
        origin_local_site_id: None,
        ..PersonInsertForm::test_form(remote.instance.id, "local_only_follower")
      },
    )
    .await?;
    let community = Community::update(
      &mut db,
      community.id,
      &CommunityUpdateForm {
        federated: Some(false),
        ..Default::default()
      },
    )
    .await?;
    let follow = Follow::new(
      &local_only_person.into(),
      &Either::Left(community.clone().into()),
      &context,
    )?;
    assert!(follow.receive(&context).await.is_err());
    match_outgoing_activities(
      SendActivityData::CommunityFederationTransition(data.person.clone(), community.clone(), true),
      &context,
    )
    .await?;
    let queued = SentActivity::list_for_site(&mut db, data.local_site.id).await?;
    assert!(queued.iter().any(|activity| {
      activity
        .data
        .get("object")
        .and_then(|o| o.get("type"))
        .and_then(|t| t.as_str())
        == Some("Delete")
    }));
    match_outgoing_activities(
      SendActivityData::CommunityFederationTransition(
        data.person.clone(),
        community.clone(),
        false,
      ),
      &context,
    )
    .await?;
    let queued = SentActivity::list_for_site(&mut db, data.local_site.id).await?;
    assert!(
      queued
        .iter()
        .any(|activity| activity.data.to_string().contains("\"type\":\"Undo\""))
    );
    Community::delete(&mut db, community.id).await?;
    remote.delete(&mut db).await?;
    data.delete(&mut db).await?;
    Ok(())
  }

  #[tokio::test]
  #[serial]
  async fn banned_remote_community_rejects_follow() -> LemmyResult<()> {
    let pool = build_db_pool_for_tests();
    let mut db = (&pool).into();
    let data = TestData::create(&mut db).await?;
    let remote = TestData::create(&mut db).await?;
    let base = LemmyContext::init_test_context().await;
    let context = LemmyContext::with_test_tenant(&base, data.local_site.id).await?;
    let community = Community::create(
      &mut db,
      &CommunityInsertForm {
        local: Some(false),
        origin_local_site_id: None,
        ..CommunityInsertForm::new(
          remote.instance.id,
          "banned_remote_follow".into(),
          "key".into(),
        )
      },
    )
    .await?;
    ensure_community_site(&mut db, data.local_site.id, community.id).await?;
    CommunityBan::ban(
      &mut db,
      &CommunityBanForm::new(data.local_site.id, community.id),
    )
    .await?;
    let person = Person::create(
      &mut db,
      &PersonInsertForm {
        local: Some(false),
        origin_local_site_id: None,
        ..PersonInsertForm::test_form(remote.instance.id, "banned_remote_follower")
      },
    )
    .await?;

    let follow = Follow::new(
      &person.clone().into(),
      &Either::Left(community.clone().into()),
      &context,
    )?;
    assert!(follow.receive(&context).await.is_err());
    assert!(
      CommunityActions::read(&mut db, community.id, person.id)
        .await
        .is_err()
    );
    assert!(!CommunityBan::is_banned_for_site(&mut db, remote.local_site.id, community.id).await?);

    remote.delete(&mut db).await?;
    data.delete(&mut db).await
  }
}

async fn get_follow_state(
  c: &Community,
  person: &Person,
  context: &Data<LemmyContext>,
) -> LemmyResult<CommunityFollowerState> {
  match c.join_policy.as_str() {
    "open" => Ok(CommunityFollowerState::Accepted),
    "approval" => {
      // Auto-accept follow requests from mods (e.g. when a mod unfollows and refollows)
      if CommunityModeratorView::check_is_community_moderator(&mut context.pool(), c.id, person.id)
        .await
        .is_ok()
      {
        Ok(CommunityFollowerState::Accepted)
      } else {
        Ok(CommunityFollowerState::ApprovalRequired)
      }
    }
    _ => Err(LemmyErrorType::NotFound.into()),
  }
}
