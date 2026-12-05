use chrono::{DateTime, Utc};
#[cfg(feature = "full")]
use lemmy_db_schema_file::schema::community_invitation;
use lemmy_db_schema_file::{
  PersonId,
  newtypes::{CommunityId, CommunityInvitationId},
};
use lemmy_diesel_utils::dburl::DbUrl;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "full", derive(Queryable, Selectable, Identifiable))]
#[cfg_attr(feature = "full", diesel(table_name = community_invitation))]
#[cfg_attr(feature = "full", diesel(check_for_backend(diesel::pg::Pg)))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(export))]
pub struct CommunityInvitation {
  pub id: CommunityInvitationId,
  pub community_id: CommunityId,
  pub recipient_id: PersonId,
  pub issuer_id: Option<PersonId>,
  pub activity_id: Option<DbUrl>,
  pub status: String,
  pub published_at: DateTime<Utc>,
  pub updated_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "full", derive(Insertable))]
#[cfg_attr(feature = "full", diesel(table_name = community_invitation))]
pub struct CommunityInvitationInsertForm {
  pub community_id: CommunityId,
  pub recipient_id: PersonId,
  pub issuer_id: Option<PersonId>,
  pub activity_id: Option<DbUrl>,
}
