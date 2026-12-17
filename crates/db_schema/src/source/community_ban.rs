use chrono::{DateTime, Utc};
#[cfg(feature = "full")]
use diesel::{Queryable, Selectable};
use lemmy_db_schema_file::newtypes::{CommunityId, LocalSiteId};
#[cfg(feature = "full")]
use lemmy_db_schema_file::schema::community_ban;
use serde::{Deserialize, Serialize};

/// A site-local ban for a non-local community.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "full", derive(Queryable, Selectable))]
#[cfg_attr(feature = "full", diesel(table_name = community_ban))]
#[cfg_attr(feature = "full", diesel(primary_key(local_site_id, community_id)))]
#[cfg_attr(feature = "full", diesel(check_for_backend(diesel::pg::Pg)))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct CommunityBan {
  pub local_site_id: LocalSiteId,
  pub community_id: CommunityId,
  pub published_at: DateTime<Utc>,
  pub updated_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Default, derive_new::new)]
#[cfg_attr(feature = "full", derive(Insertable, AsChangeset))]
#[cfg_attr(feature = "full", diesel(table_name = community_ban))]
pub struct CommunityBanForm {
  pub local_site_id: LocalSiteId,
  pub community_id: CommunityId,
  #[new(default)]
  pub updated_at: Option<DateTime<Utc>>,
}
