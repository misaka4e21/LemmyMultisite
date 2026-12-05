use crate::{
  generate_activity_id,
  protocol::{
    IdOrNestedObject,
    following::invite::{AcceptInvitation, InviteActivityType, InviteCommunity, RejectInvitation},
  },
  send_lemmy_activity,
};
use activitypub_federation::{
  config::Data,
  kinds::activity::{AcceptType, RejectType},
  protocol::verification::verify_urls_match,
  traits::{Activity, Actor},
};
use diesel::{ExpressionMethods, QueryDsl};
use diesel_async::RunQueryDsl;
use lemmy_api_utils::{context::LemmyContext, utils::check_community_deleted_removed};
use lemmy_apub_objects::objects::{community::ApubCommunity, person::ApubPerson};
use lemmy_db_schema::source::{
  activity::ActivitySendTargets,
  community::{Community, CommunityActions, CommunityFollowerForm},
  community_invitation::CommunityInvitation,
  person::Person,
};
use lemmy_db_schema_file::schema::local_user;
use lemmy_db_schema_file::{PersonId, enums::CommunityFollowerState};
use lemmy_diesel_utils::{connection::get_conn, traits::Crud};
use lemmy_utils::error::{LemmyError, LemmyErrorType, LemmyResult};
use url::Url;

impl InviteCommunity {
  pub fn new(
    community: &Community,
    target: &Person,
    context: &Data<LemmyContext>,
  ) -> LemmyResult<Self> {
    let id = generate_activity_id(InviteActivityType::Invite, context)?;
    Ok(Self {
      actor: community.ap_id.clone().into(),
      to: Some([target.ap_id.clone().into()]),
      object: community.ap_id.inner().clone(),
      target: target.ap_id.clone().into(),
      kind: InviteActivityType::Invite,
      id,
    })
  }

  pub async fn send(
    &self,
    community: &ApubCommunity,
    target: &Person,
    context: &Data<LemmyContext>,
  ) -> LemmyResult<()> {
    let inbox = ActivitySendTargets::to_inbox(target.inbox_url.clone().into());
    send_lemmy_activity(context, self.clone(), community, inbox, true).await
  }
}

impl AcceptInvitation {
  pub fn new(
    invite: InviteCommunity,
    actor: &Person,
    community: &Community,
    context: &Data<LemmyContext>,
  ) -> LemmyResult<Self> {
    Ok(Self {
      actor: actor.ap_id.clone().into(),
      to: Some([community.ap_id.clone().into()]),
      object: IdOrNestedObject::NestedObject(invite),
      kind: AcceptType::Accept,
      id: generate_activity_id(AcceptType::Accept, context)?,
    })
  }
}

impl RejectInvitation {
  pub fn new(
    invite: InviteCommunity,
    actor: &Person,
    community: &Community,
    context: &Data<LemmyContext>,
  ) -> LemmyResult<Self> {
    Ok(Self {
      actor: actor.ap_id.clone().into(),
      to: Some([community.ap_id.clone().into()]),
      object: IdOrNestedObject::NestedObject(invite),
      kind: RejectType::Reject,
      id: generate_activity_id(RejectType::Reject, context)?,
    })
  }
}

pub async fn send_invitation_response(
  community: Community,
  recipient: Person,
  invite: InviteCommunity,
  accept: bool,
  context: &Data<LemmyContext>,
) -> LemmyResult<()> {
  let actor = ApubPerson::from(recipient);
  let target = ApubCommunity::from(community.clone());
  let inbox = ActivitySendTargets::to_inbox(target.shared_inbox_or_inbox());
  if accept {
    let activity = AcceptInvitation::new(invite, &actor.0, &community, context)?;
    send_lemmy_activity(context, activity, &actor, inbox, true).await
  } else {
    let activity = RejectInvitation::new(invite, &actor.0, &community, context)?;
    send_lemmy_activity(context, activity, &actor, inbox, true).await
  }
}

#[async_trait::async_trait]
impl Activity for InviteCommunity {
  type DataType = LemmyContext;
  type Error = LemmyError;

  fn id(&self) -> &Url {
    &self.id
  }
  fn actor(&self) -> &Url {
    self.actor.inner()
  }

  async fn verify(&self, context: &Data<Self::DataType>) -> LemmyResult<()> {
    verify_urls_match(self.actor.inner(), &self.object)?;
    if let Some(to) = &self.to {
      verify_urls_match(to[0].inner(), self.target.inner())?;
    }
    let target = self.target.dereference_local(context).await?.0;
    if !target.local {
      return Err(LemmyErrorType::NotFound.into());
    }
    Ok(())
  }

  async fn receive(self, context: &Data<Self::DataType>) -> LemmyResult<()> {
    let community = self.actor.dereference(context).await?;
    check_community_deleted_removed(&community)?;
    let local_site_id = context.site_view()?.local_site.id;
    if community.origin_local_site_id == Some(local_site_id)
      || !community.can_federate()
      || community.access_policy == "private"
    {
      return Err(LemmyErrorType::NotFound.into());
    }
    let target = self.target.dereference_local(context).await?.0;
    let mut pool = context.pool();
    let conn = &mut get_conn(&mut pool).await?;
    let preference = local_user::table
      .filter(local_user::person_id.eq(target.id))
      .filter(local_user::local_site_id.eq(context.site_view()?.local_site.id))
      .select(local_user::community_invitation_preference)
      .first::<String>(conn)
      .await?;
    if !target.local || preference == "reject_all" {
      return Err(LemmyErrorType::NotFound.into());
    }
    if CommunityInvitation::read_pending_for_recipient(&mut context.pool(), community.id, target.id)
      .await
      .is_err()
    {
      CommunityInvitation::create(
        &mut context.pool(),
        &lemmy_db_schema::source::community_invitation::CommunityInvitationInsertForm {
          community_id: community.id,
          recipient_id: target.id,
          issuer_id: None,
          activity_id: Some(self.id.into()),
        },
      )
      .await?;
    }
    Ok(())
  }
}

async fn receive_response(
  actor: PersonId,
  object: IdOrNestedObject<InviteCommunity>,
  accept: bool,
  context: &Data<LemmyContext>,
) -> LemmyResult<()> {
  let actor = Person::read(&mut context.pool(), actor).await?;
  let invite = object.dereference(context).await?;
  let community = invite.actor.dereference(context).await?;
  if community.origin_local_site_id != Some(context.site_view()?.local_site.id)
    || invite.object != community.ap_id.inner().clone()
  {
    return Err(LemmyErrorType::NotFound.into());
  }
  let invitation =
    CommunityInvitation::read_for_community_recipient(&mut context.pool(), community.id, actor.id)
      .await?;
  if invitation.activity_id.as_ref().map(|id| id.inner()) != Some(&invite.id) {
    return Err(LemmyErrorType::NotFound.into());
  }
  if invitation.status == "rejected" && accept {
    return Err(LemmyErrorType::CouldntUpdate.into());
  }
  if invitation.status == "rejected" && !accept {
    return Ok(());
  }
  if accept {
    CommunityActions::follow_preserving_accepted(
      &mut context.pool(),
      &CommunityFollowerForm::new(community.id, actor.id, CommunityFollowerState::Accepted),
    )
    .await?;
  }
  CommunityInvitation::set_status(
    &mut context.pool(),
    invitation.id,
    if accept { "accepted" } else { "rejected" },
  )
  .await?;
  Ok(())
}

#[async_trait::async_trait]
impl Activity for AcceptInvitation {
  type DataType = LemmyContext;
  type Error = LemmyError;
  fn id(&self) -> &Url {
    &self.id
  }
  fn actor(&self) -> &Url {
    self.actor.inner()
  }
  async fn verify(&self, context: &Data<Self::DataType>) -> LemmyResult<()> {
    let invite = self.object.dereference(context).await?;
    verify_urls_match(self.actor.inner(), invite.target.inner())?;
    Ok(())
  }
  async fn receive(self, context: &Data<Self::DataType>) -> LemmyResult<()> {
    let actor = self.actor.dereference_local(context).await?.0;
    receive_response(actor.id, self.object, true, context).await
  }
}

#[async_trait::async_trait]
impl Activity for RejectInvitation {
  type DataType = LemmyContext;
  type Error = LemmyError;
  fn id(&self) -> &Url {
    &self.id
  }
  fn actor(&self) -> &Url {
    self.actor.inner()
  }
  async fn verify(&self, context: &Data<Self::DataType>) -> LemmyResult<()> {
    let invite = self.object.dereference(context).await?;
    verify_urls_match(self.actor.inner(), invite.target.inner())?;
    Ok(())
  }
  async fn receive(self, context: &Data<Self::DataType>) -> LemmyResult<()> {
    let actor = self.actor.dereference_local(context).await?.0;
    receive_response(actor.id, self.object, false, context).await
  }
}
