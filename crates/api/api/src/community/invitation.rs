use activitypub_federation::config::Data;
use actix_web::web::Json;
use chrono::Utc;
use diesel::{ExpressionMethods, OptionalExtension, QueryDsl, SelectableHelper};
use diesel_async::{AsyncConnection, RunQueryDsl};
use lemmy_api_utils::{
  context::LemmyContext,
  tenant::TenantContext,
  utils::{check_community_global_mod_action, check_local_user_banned_or_deleted},
};
use lemmy_apub_activities::{
  following::invitation::send_invitation_response, protocol::following::invite::InviteCommunity,
};
use lemmy_apub_objects::{objects::community::ApubCommunity, utils::protocol::Id};
use lemmy_db_schema::{
  source::{
    community::{Community, CommunityActions, CommunityFollowerForm},
    community_invitation::{CommunityInvitation, CommunityInvitationInsertForm},
    instance::InstanceActions,
    person::Person,
  },
  traits::Followable,
};
use lemmy_db_schema_file::{
  PersonId,
  enums::CommunityFollowerState,
  schema::{
    community, community_actions, community_invitation, community_site, instance_actions,
    local_user, person,
  },
};
use lemmy_db_views_community::api::{
  CommunityInvitationActionResponse, CommunityInvitationsResponse, InviteCommunityMember,
  RespondCommunityInvitation,
};
use lemmy_db_views_community_moderator::CommunityPersonBanView;
use lemmy_db_views_local_user::LocalUserView;
use lemmy_diesel_utils::{connection::get_conn, traits::Crud};
use lemmy_utils::error::{LemmyError, LemmyErrorType, LemmyResult};

/// Invite a local or remote account, or directly add a consenting local account.
pub async fn invite_community_member(
  Json(data): Json<InviteCommunityMember>,
  context: Data<LemmyContext>,
  actor: LocalUserView,
  tenant: TenantContext,
) -> LemmyResult<Json<CommunityInvitationActionResponse>> {
  check_local_user_banned_or_deleted(&actor)?;
  let site_id = tenant.local_site().id;
  let pool = &mut context.pool();
  let target_person = Person::read(pool, data.person_id).await?;
  let target_is_local = target_person.origin_local_site_id == Some(site_id);
  let conn = &mut get_conn(pool).await?;
  let response = conn
    .transaction::<_, LemmyError, _>(async |conn| {
      let community = community::table
        .find(data.community_id)
        .for_update()
        .select(Community::as_select())
        .first::<Community>(conn)
        .await?;
      let visible_on_site = community_site::table
        .find((site_id, community.id))
        .filter(community_site::removed.eq(false))
        .for_update()
        .select(community_site::community_id)
        .first::<lemmy_db_schema_file::newtypes::CommunityId>(conn)
        .await
        .optional()?
        .is_some();
      if !visible_on_site
        || (community.origin_local_site_id != Some(site_id) && !community.can_federate())
      {
        return Err(LemmyErrorType::NotFound.into());
      }
      local_user::table
        .find(actor.local_user.id)
        .for_update()
        .select(local_user::id)
        .first::<lemmy_db_schema_file::newtypes::LocalUserId>(conn)
        .await?;
      person::table
        .find(actor.person.id)
        .for_update()
        .select(person::id)
        .first::<PersonId>(conn)
        .await?;
      instance_actions::table
        .find((actor.person.id, actor.person.instance_id))
        .for_update()
        .select(instance_actions::person_id)
        .first::<PersonId>(conn)
        .await
        .optional()?;
      community_actions::table
        .find((actor.person.id, community.id))
        .for_update()
        .select(community_actions::person_id)
        .first::<PersonId>(conn)
        .await
        .optional()?;
      let actor = LocalUserView::read(&mut conn.into(), actor.local_user.id).await?;
      check_community_global_mod_action(&actor, &community, false, &mut conn.into()).await?;

      if target_is_local {
        local_user::table
          .filter(local_user::person_id.eq(data.person_id))
          .filter(local_user::local_site_id.eq(site_id))
          .for_update()
          .select(local_user::id)
          .first::<lemmy_db_schema_file::newtypes::LocalUserId>(conn)
          .await
          .optional()?
          .ok_or(LemmyErrorType::NotFound)?;
      }
      person::table
        .find(data.person_id)
        .for_update()
        .select(person::id)
        .first::<PersonId>(conn)
        .await?;
      if target_is_local {
        let target =
          LocalUserView::read_person_for_site(&mut conn.into(), data.person_id, site_id).await?;
        check_local_user_banned_or_deleted(&target)?;
        let preference = target.local_user.community_invitation_preference.as_str();
        if preference == "reject_all" || (data.add_directly && preference != "allow_additions") {
          return Err(LemmyErrorType::NotFound.into());
        }
      } else if data.add_directly || !community.can_federate() {
        return Err(LemmyErrorType::NotFound.into());
      }
      instance_actions::table
        .find((data.person_id, community.instance_id))
        .for_update()
        .select(instance_actions::person_id)
        .first::<PersonId>(conn)
        .await
        .optional()?;
      InstanceActions::check_ban(&mut conn.into(), data.person_id, community.instance_id).await?;
      CommunityPersonBanView::check(&mut conn.into(), data.person_id, community.id).await?;

      if data.add_directly {
        let existing = community_actions::table
          .find((data.person_id, community.id))
          .for_update()
          .select(community_actions::follow_state)
          .first::<Option<CommunityFollowerState>>(conn)
          .await
          .optional()?;
        let already_following = existing == Some(Some(CommunityFollowerState::Accepted));
        if !already_following {
          let form = CommunityFollowerForm::new(
            community.id,
            data.person_id,
            CommunityFollowerState::Accepted,
          );
          CommunityActions::follow(&mut conn.into(), &form).await?;
        }
        // The follow upsert locks the ban row, including when it did not exist before.
        CommunityPersonBanView::check(&mut conn.into(), data.person_id, community.id).await?;
        Ok(CommunityInvitationActionResponse {
          invitation: None,
          added: !already_following,
        })
      } else {
        let form = CommunityInvitationInsertForm {
          community_id: community.id,
          recipient_id: data.person_id,
          issuer_id: Some(actor.person.id),
          activity_id: None,
        };
        let invitation = CommunityInvitation::create(&mut conn.into(), &form).await?;
        Ok(CommunityInvitationActionResponse {
          invitation: Some(invitation),
          added: false,
        })
      }
    })
    .await?;
  if !target_is_local && let Some(invitation) = response.invitation.clone() {
    let community = Community::read(&mut context.pool(), invitation.community_id).await?;
    let target = Person::read(&mut context.pool(), invitation.recipient_id).await?;
    let invite = InviteCommunity::new(&community, &target, &context)?;
    invite
      .send(&ApubCommunity::from(community), &target, &context)
      .await?;
    let invitation = CommunityInvitation::set_activity_id(
      &mut context.pool(),
      invitation.id,
      invite.id().clone().into(),
    )
    .await?;
    return Ok(Json(CommunityInvitationActionResponse {
      invitation: Some(invitation),
      added: false,
    }));
  }
  Ok(Json(response))
}

pub async fn list_community_invitations(
  context: Data<LemmyContext>,
  user: LocalUserView,
) -> LemmyResult<Json<CommunityInvitationsResponse>> {
  check_local_user_banned_or_deleted(&user)?;
  let invitations = CommunityInvitation::list_pending(
    &mut context.pool(),
    user.person.id,
    user.local_user.local_site_id,
  )
  .await?;
  Ok(Json(CommunityInvitationsResponse { invitations }))
}

/// The recipient's decision is applied together with the membership change.
pub async fn respond_community_invitation(
  Json(data): Json<RespondCommunityInvitation>,
  context: Data<LemmyContext>,
  user: LocalUserView,
  tenant: TenantContext,
) -> LemmyResult<Json<CommunityInvitationActionResponse>> {
  check_local_user_banned_or_deleted(&user)?;
  let site_id = tenant.local_site().id;
  let pool = &mut context.pool();
  let conn = &mut get_conn(pool).await?;
  let response = conn
    .transaction::<_, LemmyError, _>(async |conn| {
      let invitation = community_invitation::table
        .find(data.invitation_id)
        .filter(community_invitation::recipient_id.eq(user.person.id))
        .for_update()
        .select(CommunityInvitation::as_select())
        .first::<CommunityInvitation>(conn)
        .await?;
      let community = community::table
        .find(invitation.community_id)
        .for_update()
        .select(Community::as_select())
        .first::<Community>(conn)
        .await?;
      let visible_on_site = community_site::table
        .find((site_id, community.id))
        .filter(community_site::removed.eq(false))
        .for_update()
        .select(community_site::community_id)
        .first::<lemmy_db_schema_file::newtypes::CommunityId>(conn)
        .await
        .optional()?
        .is_some();
      if !community.local
        || !visible_on_site
        || (community.origin_local_site_id != Some(site_id) && !community.can_federate())
      {
        return Err(LemmyErrorType::NotFound.into());
      }
      let requested_status = if data.accept { "accepted" } else { "rejected" };
      if invitation.status == requested_status {
        return Ok(CommunityInvitationActionResponse {
          invitation: Some(invitation),
          added: false,
        });
      }
      if invitation.status != "pending" {
        return Err(LemmyErrorType::CouldntUpdate.into());
      }

      if community.origin_local_site_id != Some(site_id) {
        if data.accept
          && let Some(issuer_id) = invitation.issuer_id
          && Person::read(&mut conn.into(), issuer_id)
            .await?
            .origin_local_site_id
            == Some(site_id)
        {
          let issuer =
            LocalUserView::read_person_for_site(&mut conn.into(), issuer_id, site_id).await?;
          check_community_global_mod_action(&issuer, &community, false, &mut conn.into()).await?;
        }
        local_user::table
          .filter(local_user::person_id.eq(user.person.id))
          .filter(local_user::local_site_id.eq(site_id))
          .for_update()
          .select(local_user::id)
          .first::<lemmy_db_schema_file::newtypes::LocalUserId>(conn)
          .await?;
        if data.accept && user.local_user.community_invitation_preference == "reject_all" {
          return Err(LemmyErrorType::NotFound.into());
        }
        if data.accept {
          CommunityActions::follow_preserving_accepted(
            &mut conn.into(),
            &CommunityFollowerForm::new(
              community.id,
              user.person.id,
              CommunityFollowerState::Accepted,
            ),
          )
          .await?;
        }
        let invitation = diesel::update(community_invitation::table.find(invitation.id))
          .set((
            community_invitation::status.eq(requested_status),
            community_invitation::updated_at.eq(Some(Utc::now())),
          ))
          .returning(CommunityInvitation::as_returning())
          .get_result::<CommunityInvitation>(conn)
          .await?;
        return Ok(CommunityInvitationActionResponse {
          invitation: Some(invitation),
          added: data.accept,
        });
      }

      let mut added = false;
      if data.accept {
        let issuer_id = invitation.issuer_id.ok_or(LemmyErrorType::NotFound)?;
        local_user::table
          .filter(local_user::person_id.eq(user.person.id))
          .filter(local_user::local_site_id.eq(site_id))
          .for_update()
          .select(local_user::id)
          .first::<lemmy_db_schema_file::newtypes::LocalUserId>(conn)
          .await?;
        person::table
          .find(user.person.id)
          .for_update()
          .select(person::id)
          .first::<PersonId>(conn)
          .await?;
        let recipient =
          LocalUserView::read_person_for_site(&mut conn.into(), user.person.id, site_id).await?;
        check_local_user_banned_or_deleted(&recipient)?;
        if recipient.local_user.community_invitation_preference == "reject_all" {
          return Err(LemmyErrorType::NotFound.into());
        }
        local_user::table
          .filter(local_user::person_id.eq(issuer_id))
          .filter(local_user::local_site_id.eq(site_id))
          .for_update()
          .select(local_user::id)
          .first::<lemmy_db_schema_file::newtypes::LocalUserId>(conn)
          .await?;
        person::table
          .find(issuer_id)
          .for_update()
          .select(person::id)
          .first::<PersonId>(conn)
          .await?;
        community_actions::table
          .find((issuer_id, community.id))
          .for_update()
          .select(community_actions::person_id)
          .first::<PersonId>(conn)
          .await
          .optional()?;
        let issuer =
          LocalUserView::read_person_for_site(&mut conn.into(), issuer_id, site_id).await?;
        instance_actions::table
          .find((issuer.person.id, issuer.person.instance_id))
          .for_update()
          .select(instance_actions::person_id)
          .first::<PersonId>(conn)
          .await
          .optional()?;
        let issuer =
          LocalUserView::read_person_for_site(&mut conn.into(), issuer_id, site_id).await?;
        check_community_global_mod_action(&issuer, &community, false, &mut conn.into()).await?;
        instance_actions::table
          .find((user.person.id, community.instance_id))
          .for_update()
          .select(instance_actions::person_id)
          .first::<PersonId>(conn)
          .await
          .optional()?;
        InstanceActions::check_ban(&mut conn.into(), user.person.id, community.instance_id).await?;
        let existing = community_actions::table
          .find((user.person.id, community.id))
          .for_update()
          .select(community_actions::follow_state)
          .first::<Option<CommunityFollowerState>>(conn)
          .await
          .optional()?;
        if existing != Some(Some(CommunityFollowerState::Accepted)) {
          let form = CommunityFollowerForm::new(
            community.id,
            user.person.id,
            CommunityFollowerState::Accepted,
          );
          CommunityActions::follow(&mut conn.into(), &form).await?;
          added = true;
        }
        CommunityPersonBanView::check(&mut conn.into(), user.person.id, community.id).await?;
      }
      let invitation = diesel::update(community_invitation::table.find(invitation.id))
        .set((
          community_invitation::status.eq(requested_status),
          community_invitation::updated_at.eq(Some(Utc::now())),
        ))
        .returning(CommunityInvitation::as_returning())
        .get_result::<CommunityInvitation>(conn)
        .await?;
      Ok(CommunityInvitationActionResponse {
        invitation: Some(invitation),
        added,
      })
    })
    .await?;
  if let Some(invitation) = response.invitation.clone()
    && let Some(activity_id) = invitation.activity_id.clone()
  {
    let community = Community::read(&mut context.pool(), invitation.community_id).await?;
    if community.origin_local_site_id != Some(site_id) {
      let invite =
        InviteCommunity::from_stored(&community, &user.person, activity_id.inner().clone());
      send_invitation_response(community, user.person, invite, data.accept, &context).await?;
    }
  }
  Ok(Json(response))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::local_user::{save_settings::save_user_settings, unread_counts::get_unread_counts};
  use activitypub_federation::traits::Activity;
  use lemmy_apub_activities::activity_lists::SharedInboxActivities;
  use lemmy_db_schema::{
    impls::presence::ensure_community_site,
    source::{
      activity::SentActivity,
      community::{CommunityInsertForm, CommunityModeratorForm, CommunityPersonBanForm},
      local_user::{LocalUser, LocalUserInsertForm, LocalUserUpdateForm},
      person::{Person, PersonInsertForm},
    },
    test_data::TestData,
    traits::Bannable,
  };
  use lemmy_db_schema_file::enums::CommunityInvitationPreference;
  use lemmy_db_views_site::SiteView;
  use lemmy_db_views_site::api::SaveUserSettings;
  use lemmy_diesel_utils::traits::Crud;
  use serial_test::serial;

  #[tokio::test]
  #[serial]
  async fn remote_invitation_requires_acceptance_before_membership() -> LemmyResult<()> {
    let base = LemmyContext::init_test_context().await;
    let data = TestData::create(&mut base.pool()).await?;
    let remote = TestData::create(&mut base.pool()).await?;
    let admin_person = Person::create(
      &mut base.pool(),
      &PersonInsertForm {
        origin_local_site_id: Some(data.local_site.id),
        ..PersonInsertForm::test_form(data.instance.id, "remote_invite_admin")
      },
    )
    .await?;
    LocalUser::create(
      &mut base.pool(),
      &LocalUserInsertForm {
        local_site_id: data.local_site.id,
        ..LocalUserInsertForm::test_form_admin(admin_person.id)
      },
      vec![],
    )
    .await?;
    LocalUser::create(
      &mut base.pool(),
      &LocalUserInsertForm {
        local_site_id: remote.local_site.id,
        ..LocalUserInsertForm::test_form(remote.person.id)
      },
      vec![],
    )
    .await?;
    let community = Community::create(
      &mut base.pool(),
      &CommunityInsertForm {
        local: Some(true),
        origin_local_site_id: Some(data.local_site.id),
        ..CommunityInsertForm::new(data.instance.id, "remote_invitation".into(), "key".into())
      },
    )
    .await?;
    ensure_community_site(&mut base.pool(), data.local_site.id, community.id).await?;
    ensure_community_site(&mut base.pool(), remote.local_site.id, community.id).await?;
    let context_a = LemmyContext::with_test_tenant(&base, data.local_site.id).await?;
    let context_b = LemmyContext::with_test_tenant(&base, remote.local_site.id).await?;
    let admin =
      LocalUserView::read_person_for_site(&mut base.pool(), admin_person.id, data.local_site.id)
        .await?;
    let tenant_a = TenantContext {
      hostname: data.local_site.hostname.clone(),
      scheme: "http".into(),
      site_view: SiteView::read_by_id(&mut base.pool(), data.local_site.id).await?,
    };
    let invite = invite_community_member(
      Json(InviteCommunityMember {
        community_id: community.id,
        person_id: remote.person.id,
        add_directly: false,
      }),
      context_a.clone(),
      admin,
      tenant_a,
    )
    .await?;
    assert!(
      invite
        .invitation
        .as_ref()
        .is_some_and(|i| i.activity_id.is_some())
    );

    let queued = SentActivity::list_for_site(&mut base.pool(), data.local_site.id).await?;
    let invite_activity = queued
      .iter()
      .find(|a| a.data.get("type").and_then(|v| v.as_str()) == Some("Invite"))
      .ok_or(LemmyErrorType::NotFound)?;
    let activity: SharedInboxActivities = serde_json::from_value(invite_activity.data.clone())?;
    activity.verify(&context_b).await?;
    activity.receive(&context_b).await?;
    let invitations =
      CommunityInvitation::list_pending(&mut base.pool(), remote.person.id, remote.local_site.id)
        .await?;
    assert_eq!(invitations.len(), 1);
    let remote_user =
      LocalUserView::read_person_for_site(&mut base.pool(), remote.person.id, remote.local_site.id)
        .await?;
    let tenant_b = TenantContext {
      hostname: remote.local_site.hostname.clone(),
      scheme: "http".into(),
      site_view: SiteView::read_by_id(&mut base.pool(), remote.local_site.id).await?,
    };
    respond_community_invitation(
      Json(RespondCommunityInvitation {
        invitation_id: invitations[0].id,
        accept: true,
      }),
      context_b.clone(),
      remote_user,
      tenant_b,
    )
    .await?;
    let queued = SentActivity::list_for_site(&mut base.pool(), remote.local_site.id).await?;
    let accept_activity = queued
      .iter()
      .find(|a| a.data.get("type").and_then(|v| v.as_str()) == Some("Accept"))
      .ok_or(LemmyErrorType::NotFound)?;
    let activity: SharedInboxActivities = serde_json::from_value(accept_activity.data.clone())?;
    activity.verify(&context_a).await?;
    activity.receive(&context_a).await?;
    assert_eq!(
      CommunityActions::read(&mut base.pool(), community.id, remote.person.id)
        .await?
        .follow_state,
      Some(CommunityFollowerState::Accepted)
    );
    assert_eq!(
      CommunityInvitation::read_for_recipient(
        &mut base.pool(),
        invitations[0].id,
        remote.person.id
      )
      .await?
      .status,
      "accepted"
    );

    let remote_reject_person = Person::create(
      &mut base.pool(),
      &PersonInsertForm {
        origin_local_site_id: Some(remote.local_site.id),
        ..PersonInsertForm::test_form(remote.instance.id, "remote_reject")
      },
    )
    .await?;
    LocalUser::create(
      &mut base.pool(),
      &LocalUserInsertForm {
        local_site_id: remote.local_site.id,
        ..LocalUserInsertForm::test_form(remote_reject_person.id)
      },
      vec![],
    )
    .await?;
    let admin =
      LocalUserView::read_person_for_site(&mut base.pool(), admin_person.id, data.local_site.id)
        .await?;
    assert!(
      invite_community_member(
        Json(InviteCommunityMember {
          community_id: community.id,
          person_id: remote_reject_person.id,
          add_directly: true
        }),
        context_a.clone(),
        admin.clone(),
        TenantContext {
          hostname: data.local_site.hostname.clone(),
          scheme: "http".into(),
          site_view: SiteView::read_by_id(&mut base.pool(), data.local_site.id).await?,
        },
      )
      .await
      .is_err()
    );
    let reject_invite = invite_community_member(
      Json(InviteCommunityMember {
        community_id: community.id,
        person_id: remote_reject_person.id,
        add_directly: false,
      }),
      context_a.clone(),
      admin,
      TenantContext {
        hostname: data.local_site.hostname.clone(),
        scheme: "http".into(),
        site_view: SiteView::read_by_id(&mut base.pool(), data.local_site.id).await?,
      },
    )
    .await?;
    let queued = SentActivity::list_for_site(&mut base.pool(), data.local_site.id).await?;
    let invite_activity = queued
      .iter()
      .rev()
      .find(|a| a.data.get("type").and_then(|v| v.as_str()) == Some("Invite"))
      .ok_or(LemmyErrorType::NotFound)?;
    let activity: SharedInboxActivities = serde_json::from_value(invite_activity.data.clone())?;
    activity.verify(&context_b).await?;
    activity.receive(&context_b).await?;
    let reject_invitation = reject_invite
      .invitation
      .clone()
      .ok_or(LemmyErrorType::NotFound)?;
    let remote_reject_user = LocalUserView::read_person_for_site(
      &mut base.pool(),
      remote_reject_person.id,
      remote.local_site.id,
    )
    .await?;
    respond_community_invitation(
      Json(RespondCommunityInvitation {
        invitation_id: reject_invitation.id,
        accept: false,
      }),
      context_b,
      remote_reject_user,
      TenantContext {
        hostname: remote.local_site.hostname.clone(),
        scheme: "http".into(),
        site_view: SiteView::read_by_id(&mut base.pool(), remote.local_site.id).await?,
      },
    )
    .await?;
    let queued = SentActivity::list_for_site(&mut base.pool(), remote.local_site.id).await?;
    let reject_activity = queued
      .iter()
      .rev()
      .find(|a| a.data.get("type").and_then(|v| v.as_str()) == Some("Reject"))
      .ok_or(LemmyErrorType::NotFound)?;
    let activity: SharedInboxActivities = serde_json::from_value(reject_activity.data.clone())?;
    activity.verify(&context_a).await?;
    activity.receive(&context_a).await?;
    assert_eq!(
      CommunityInvitation::read_for_recipient(
        &mut base.pool(),
        reject_invitation.id,
        remote_reject_person.id
      )
      .await?
      .status,
      "rejected"
    );
    assert!(
      CommunityActions::read(&mut base.pool(), community.id, remote_reject_person.id)
        .await
        .map(|a| a.follow_state != Some(CommunityFollowerState::Accepted))
        .unwrap_or(true)
    );
    Community::delete(&mut base.pool(), community.id).await?;
    remote.delete(&mut base.pool()).await?;
    data.delete(&mut base.pool()).await?;
    Ok(())
  }

  #[actix_web::test]
  #[serial]
  async fn invitation_respects_preferences_and_site_scope() -> LemmyResult<()> {
    let base = LemmyContext::init_test_context().await;
    let pool = &mut base.pool();
    let data = TestData::create(pool).await?;
    let other_site = TestData::create(pool).await?;
    let site_id = data.local_site.id;
    let admin_person = Person::create(
      pool,
      &PersonInsertForm {
        origin_local_site_id: Some(site_id),
        ..PersonInsertForm::test_form(data.instance.id, "invite_admin")
      },
    )
    .await?;
    LocalUser::create(
      pool,
      &LocalUserInsertForm {
        local_site_id: site_id,
        ..LocalUserInsertForm::test_form_admin(admin_person.id)
      },
      vec![],
    )
    .await?;
    let admin = LocalUserView::read_person_for_site(pool, admin_person.id, site_id).await?;
    LocalUser::create(
      pool,
      &LocalUserInsertForm {
        local_site_id: site_id,
        ..LocalUserInsertForm::test_form(data.person.id)
      },
      vec![],
    )
    .await?;
    let recipient = LocalUserView::read_person_for_site(pool, data.person.id, site_id).await?;
    LocalUser::create(
      pool,
      &LocalUserInsertForm {
        local_site_id: other_site.local_site.id,
        ..LocalUserInsertForm::test_form(other_site.person.id)
      },
      vec![],
    )
    .await?;
    let community = Community::create(
      pool,
      &CommunityInsertForm {
        local: Some(true),
        origin_local_site_id: Some(site_id),
        ap_id: Some(url::Url::parse(&format!("http://{}/c/invites", data.instance.domain))?.into()),
        ..CommunityInsertForm::new(data.instance.id, "invites".into(), "key".into())
      },
    )
    .await?;
    let context = LemmyContext::with_test_tenant(&base, site_id).await?;
    let tenant = TenantContext {
      hostname: data.local_site.hostname.clone(),
      scheme: "http".into(),
      site_view: SiteView::read_by_id(pool, site_id).await?,
    };
    let request = |person_id, add_directly| {
      Json(InviteCommunityMember {
        community_id: community.id,
        person_id,
        add_directly,
      })
    };
    assert!(
      invite_community_member(
        request(recipient.person.id, true),
        context.clone(),
        admin.clone(),
        tenant.clone()
      )
      .await
      .is_err()
    );
    let remote_invite = invite_community_member(
      request(other_site.person.id, false),
      context.clone(),
      admin.clone(),
      tenant.clone(),
    )
    .await?;
    assert!(remote_invite.invitation.is_some());
    CommunityInvitation::set_status(
      pool,
      remote_invite
        .invitation
        .as_ref()
        .ok_or(LemmyErrorType::NotFound)?
        .id,
      "rejected",
    )
    .await?;
    let other_admin_person = Person::create(
      pool,
      &PersonInsertForm {
        origin_local_site_id: Some(other_site.local_site.id),
        ..PersonInsertForm::test_form(other_site.instance.id, "invite_other_admin")
      },
    )
    .await?;
    LocalUser::create(
      pool,
      &LocalUserInsertForm {
        local_site_id: other_site.local_site.id,
        ..LocalUserInsertForm::test_form_admin(other_admin_person.id)
      },
      vec![],
    )
    .await?;
    let other_admin =
      LocalUserView::read_person_for_site(pool, other_admin_person.id, other_site.local_site.id)
        .await?;
    ensure_community_site(pool, other_site.local_site.id, community.id).await?;
    let other_context = LemmyContext::with_test_tenant(&base, other_site.local_site.id).await?;
    let other_tenant = TenantContext {
      hostname: other_site.local_site.hostname.clone(),
      scheme: "http".into(),
      site_view: SiteView::read_by_id(pool, other_site.local_site.id).await?,
    };
    assert!(
      invite_community_member(
        request(other_site.person.id, false),
        other_context.clone(),
        other_admin.clone(),
        other_tenant.clone()
      )
      .await
      .is_err()
    );
    CommunityActions::join(
      pool,
      &CommunityModeratorForm::new(community.id, other_admin.person.id),
    )
    .await?;
    let other_invite = invite_community_member(
      request(other_site.person.id, false),
      other_context.clone(),
      other_admin,
      other_tenant.clone(),
    )
    .await?;
    assert!(other_invite.invitation.is_some());
    assert_eq!(
      CommunityInvitation::count_pending(pool, other_site.person.id, other_site.local_site.id)
        .await?,
      1
    );
    let other_recipient =
      LocalUserView::read_person_for_site(pool, other_site.person.id, other_site.local_site.id)
        .await?;
    let other_invitation = other_invite
      .invitation
      .clone()
      .ok_or(LemmyErrorType::NotFound)?;
    CommunityActions::leave(
      pool,
      &CommunityModeratorForm::new(community.id, other_admin_person.id),
    )
    .await?;
    assert!(
      respond_community_invitation(
        Json(RespondCommunityInvitation {
          invitation_id: other_invitation.id,
          accept: true,
        }),
        other_context.clone(),
        other_recipient.clone(),
        other_tenant.clone(),
      )
      .await
      .is_err()
    );
    let reject = || {
      Json(RespondCommunityInvitation {
        invitation_id: other_invitation.id,
        accept: false,
      })
    };
    assert!(
      !respond_community_invitation(
        reject(),
        other_context.clone(),
        other_recipient.clone(),
        other_tenant.clone()
      )
      .await?
      .added
    );
    assert!(
      !respond_community_invitation(
        reject(),
        other_context.clone(),
        other_recipient.clone(),
        other_tenant.clone()
      )
      .await?
      .added
    );
    assert!(
      respond_community_invitation(
        Json(RespondCommunityInvitation {
          invitation_id: other_invitation.id,
          accept: true
        }),
        other_context,
        other_recipient,
        other_tenant,
      )
      .await
      .is_err()
    );
    let sent = invite_community_member(
      request(recipient.person.id, false),
      context.clone(),
      admin.clone(),
      tenant.clone(),
    )
    .await?;
    let invitation = sent.invitation.clone().ok_or(LemmyErrorType::NotFound)?;
    assert_eq!(
      CommunityInvitation::count_pending(pool, recipient.person.id, site_id).await?,
      1
    );
    let unread = get_unread_counts(context.clone(), recipient.clone(), tenant.clone()).await?;
    assert_eq!(unread.community_invitation_count, 1);
    save_user_settings(
      Json(SaveUserSettings {
        community_invitation_preference: Some(CommunityInvitationPreference::RejectAll),
        ..Default::default()
      }),
      context.clone(),
      recipient.clone(),
      tenant.clone(),
    )
    .await?;
    let recipient = LocalUserView::read_person_for_site(pool, data.person.id, site_id).await?;
    let decision = || {
      Json(RespondCommunityInvitation {
        invitation_id: invitation.id,
        accept: true,
      })
    };
    assert!(
      respond_community_invitation(
        decision(),
        context.clone(),
        recipient.clone(),
        tenant.clone()
      )
      .await
      .is_err()
    );
    save_user_settings(
      Json(SaveUserSettings {
        community_invitation_preference: Some(CommunityInvitationPreference::InvitationOnly),
        ..Default::default()
      }),
      context.clone(),
      recipient.clone(),
      tenant.clone(),
    )
    .await?;
    let recipient = LocalUserView::read_person_for_site(pool, data.person.id, site_id).await?;
    assert!(
      respond_community_invitation(
        decision(),
        context.clone(),
        recipient.clone(),
        tenant.clone()
      )
      .await?
      .added
    );
    assert_eq!(
      CommunityActions::read(pool, community.id, recipient.person.id)
        .await?
        .follow_state,
      Some(CommunityFollowerState::Accepted)
    );
    assert_eq!(
      CommunityInvitation::count_pending(pool, recipient.person.id, site_id).await?,
      0
    );

    let another = Person::create(
      pool,
      &PersonInsertForm {
        origin_local_site_id: Some(site_id),
        ..PersonInsertForm::test_form(data.instance.id, "invite_other")
      },
    )
    .await?;
    let another_user = LocalUser::create(
      pool,
      &LocalUserInsertForm {
        local_site_id: site_id,
        ..LocalUserInsertForm::test_form(another.id)
      },
      vec![],
    )
    .await?;
    LocalUser::update(
      pool,
      another_user.id,
      &LocalUserUpdateForm {
        community_invitation_preference: Some("allow_additions".into()),
        ..Default::default()
      },
    )
    .await?;
    assert!(
      invite_community_member(
        request(another.id, true),
        context.clone(),
        admin.clone(),
        tenant.clone()
      )
      .await?
      .added
    );
    assert_eq!(
      CommunityActions::read(pool, community.id, another.id)
        .await?
        .follow_state,
      Some(CommunityFollowerState::Accepted)
    );

    let banned = Person::create(
      pool,
      &PersonInsertForm {
        origin_local_site_id: Some(site_id),
        ..PersonInsertForm::test_form(data.instance.id, "invite_banned")
      },
    )
    .await?;
    LocalUser::create(
      pool,
      &LocalUserInsertForm {
        local_site_id: site_id,
        ..LocalUserInsertForm::test_form(banned.id)
      },
      vec![],
    )
    .await?;
    let banned_user = LocalUserView::read_person_for_site(pool, banned.id, site_id).await?;
    let sent = invite_community_member(
      request(banned.id, false),
      context.clone(),
      admin.clone(),
      tenant.clone(),
    )
    .await?;
    let banned_invitation = sent.invitation.clone().ok_or(LemmyErrorType::NotFound)?;
    CommunityActions::ban(pool, &CommunityPersonBanForm::new(community.id, banned.id)).await?;
    let banned_decision = Json(RespondCommunityInvitation {
      invitation_id: banned_invitation.id,
      accept: true,
    });
    assert!(
      respond_community_invitation(
        banned_decision,
        context.clone(),
        banned_user,
        tenant.clone()
      )
      .await
      .is_err()
    );
    assert_ne!(
      CommunityActions::read(pool, community.id, banned.id)
        .await?
        .follow_state,
      Some(CommunityFollowerState::Accepted)
    );

    Community::delete(pool, community.id).await?;
    other_site.delete(pool).await?;
    data.delete(pool).await?;
    Ok(())
  }
}
