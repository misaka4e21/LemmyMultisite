use crate::protocol::IdOrNestedObject;
use activitypub_federation::{
  fetch::object_id::ObjectId,
  kinds::activity::{AcceptType, RejectType},
  protocol::helpers::deserialize_skip_error,
};
use lemmy_apub_objects::{
  objects::{community::ApubCommunity, person::ApubPerson},
  utils::protocol::Id,
};
use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, strum::Display)]
pub enum InviteActivityType {
  Invite,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteCommunity {
  pub(crate) actor: ObjectId<ApubCommunity>,
  #[serde(deserialize_with = "deserialize_skip_error", default)]
  pub(crate) to: Option<[ObjectId<ApubPerson>; 1]>,
  pub(crate) object: Url,
  pub(crate) target: ObjectId<ApubPerson>,
  #[serde(rename = "type")]
  pub(crate) kind: InviteActivityType,
  pub(crate) id: Url,
}

impl Id for InviteCommunity {
  fn id(&self) -> &Url {
    &self.id
  }
}

impl InviteCommunity {
  pub fn from_stored(
    community: &lemmy_db_schema::source::community::Community,
    target: &lemmy_db_schema::source::person::Person,
    id: Url,
  ) -> Self {
    Self {
      actor: community.ap_id.clone().into(),
      to: Some([target.ap_id.clone().into()]),
      object: community.ap_id.inner().clone(),
      target: target.ap_id.clone().into(),
      kind: InviteActivityType::Invite,
      id,
    }
  }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptInvitation {
  pub(crate) actor: ObjectId<ApubPerson>,
  #[serde(deserialize_with = "deserialize_skip_error", default)]
  pub(crate) to: Option<[ObjectId<ApubCommunity>; 1]>,
  pub(crate) object: IdOrNestedObject<InviteCommunity>,
  #[serde(rename = "type")]
  pub(crate) kind: AcceptType,
  pub(crate) id: Url,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RejectInvitation {
  pub(crate) actor: ObjectId<ApubPerson>,
  #[serde(deserialize_with = "deserialize_skip_error", default)]
  pub(crate) to: Option<[ObjectId<ApubCommunity>; 1]>,
  pub(crate) object: IdOrNestedObject<InviteCommunity>,
  #[serde(rename = "type")]
  pub(crate) kind: RejectType,
  pub(crate) id: Url,
}
