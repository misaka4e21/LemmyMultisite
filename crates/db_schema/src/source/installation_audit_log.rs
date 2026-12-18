use chrono::{DateTime, Utc};
#[cfg(feature = "full")]
use i_love_jesus::CursorKeysModule;
use lemmy_db_schema_file::schema::installation_audit_log;
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[cfg_attr(
  feature = "full",
  derive(
    diesel::Queryable,
    diesel::Selectable,
    diesel::Identifiable,
    CursorKeysModule
  )
)]
#[cfg_attr(feature = "full", diesel(table_name = installation_audit_log))]
#[cfg_attr(feature = "full", diesel(primary_key(id)))]
#[cfg_attr(feature = "full", diesel(check_for_backend(diesel::pg::Pg)))]
#[cfg_attr(feature = "full", cursor_keys_module(name = installation_audit_log_keys))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationAuditLog {
  pub id: i32,
  pub admin_id: Option<i64>,
  pub admin_username: String,
  pub action: String,
  pub target_kind: String,
  pub target_id: Option<String>,
  #[cfg_attr(feature = "ts-rs", ts(type = "unknown"))]
  pub details: serde_json::Value,
  #[cfg_attr(feature = "ts-rs", ts(type = "string"))]
  pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "full", derive(diesel::Insertable))]
#[cfg_attr(feature = "full", diesel(table_name = installation_audit_log))]
pub struct InstallationAuditLogInsertForm {
  pub admin_id: Option<i64>,
  pub admin_username: String,
  pub action: String,
  pub target_kind: String,
  pub target_id: Option<String>,
  pub details: serde_json::Value,
}
