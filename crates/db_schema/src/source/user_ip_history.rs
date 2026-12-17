use ipnet::IpNet;
use lemmy_db_schema_file::newtypes::LocalUserId;
#[cfg(feature = "full")]
use lemmy_db_schema_file::schema::user_ip_history;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

/// One address retained for a local account.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "full", derive(Queryable, Selectable, Identifiable))]
#[cfg_attr(feature = "full", diesel(table_name = user_ip_history))]
#[cfg_attr(feature = "full", diesel(primary_key(id)))]
#[cfg_attr(feature = "full", diesel(check_for_backend(diesel::pg::Pg)))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct UserIpHistory {
  pub id: i32,
  pub user_id: LocalUserId,
  #[cfg_attr(feature = "ts-rs", ts(type = "string"))]
  pub ip_address: IpNet,
  #[cfg_attr(feature = "ts-rs", ts(type = "string"))]
  pub first_seen_at: OffsetDateTime,
  #[cfg_attr(feature = "ts-rs", ts(type = "string"))]
  pub last_seen_at: OffsetDateTime,
}

#[cfg_attr(feature = "full", derive(Insertable))]
#[cfg_attr(feature = "full", diesel(table_name = user_ip_history))]
pub struct UserIpHistoryInsertForm {
  pub user_id: LocalUserId,
  pub ip_address: IpNet,
  pub first_seen_at: OffsetDateTime,
  pub last_seen_at: OffsetDateTime,
}
