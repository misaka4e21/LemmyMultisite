#[cfg(feature = "full")]
use i_love_jesus::CursorKeysModule;
use ipnet::IpNet;
#[cfg(feature = "full")]
use lemmy_db_schema_file::schema::admin_action_log;
use lemmy_db_schema_file::{PersonId, enums::AdminActionKind, newtypes::LocalSiteId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

/// A security action recorded for a site administrator.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[cfg_attr(
  feature = "full",
  derive(Queryable, Selectable, Identifiable, CursorKeysModule)
)]
#[cfg_attr(feature = "full", diesel(table_name = admin_action_log))]
#[cfg_attr(feature = "full", diesel(primary_key(id)))]
#[cfg_attr(feature = "full", diesel(check_for_backend(diesel::pg::Pg)))]
#[cfg_attr(feature = "full", cursor_keys_module(name = admin_action_log_keys))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct AdminActionLog {
  pub id: i32,
  pub local_site_id: LocalSiteId,
  pub actor_person_id: Option<PersonId>,
  pub actor_name: String,
  pub target_person_id: Option<PersonId>,
  pub target_name: Option<String>,
  pub action: AdminActionKind,
  pub reason: Option<String>,
  #[cfg_attr(feature = "ts-rs", ts(type = "string"))]
  pub ip_address: Option<IpNet>,
  #[cfg_attr(feature = "ts-rs", ts(type = "unknown"))]
  pub details: serde_json::Value,
  #[cfg_attr(feature = "ts-rs", ts(type = "string"))]
  pub created_at: OffsetDateTime,
}

#[cfg_attr(feature = "full", derive(Insertable))]
#[cfg_attr(feature = "full", diesel(table_name = admin_action_log))]
pub struct AdminActionLogInsertForm<'a> {
  pub local_site_id: LocalSiteId,
  pub actor_person_id: Option<PersonId>,
  pub actor_name: &'a str,
  pub target_person_id: Option<PersonId>,
  pub target_name: Option<&'a str>,
  pub action: AdminActionKind,
  pub reason: Option<&'a str>,
  pub ip_address: Option<IpNet>,
  pub details: serde_json::Value,
}
