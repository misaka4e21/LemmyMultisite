use ipnet::IpNet;
use lemmy_db_schema::LocalUserSortType;
use lemmy_db_schema_file::PersonId;
use lemmy_db_schema_file::{enums::AdminActionKind, newtypes::LocalSiteId};
use lemmy_diesel_utils::pagination::PaginationCursor;
use serde::{Deserialize, Serialize};
use serde_with::skip_serializing_none;
use std::{net::IpAddr, str::FromStr};
use time::OffsetDateTime;

#[skip_serializing_none]
#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct AdminListUsers {
  pub search_term: Option<String>,
  pub banned_only: Option<bool>,
  pub ip: Option<String>,
  pub registration_ip: Option<String>,
  pub same_ip_person_id: Option<PersonId>,
  pub page_cursor: Option<PaginationCursor>,
  pub sort: Option<LocalUserSortType>,
  pub limit: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct AdminUserSecurityView {
  pub user: crate::LocalUserView,
  pub totp_2fa_enabled: bool,
  pub email_verified: bool,
  pub accepted_application: bool,
  #[cfg_attr(feature = "ts-rs", ts(type = "string"))]
  pub registration_ip: Option<IpNet>,
  #[cfg_attr(feature = "ts-rs", ts(type = "string"))]
  pub last_ip: Option<IpNet>,
  pub ip_history: Vec<UserIpHistoryView>,
  pub sessions: Vec<AdminLoginSessionView>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct UserIpHistoryView {
  #[cfg_attr(feature = "ts-rs", ts(type = "string"))]
  pub ip_address: IpNet,
  #[cfg_attr(feature = "ts-rs", ts(type = "string"))]
  pub first_seen_at: OffsetDateTime,
  #[cfg_attr(feature = "ts-rs", ts(type = "string"))]
  pub last_seen_at: OffsetDateTime,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct AdminLoginSessionView {
  #[cfg_attr(feature = "ts-rs", ts(type = "string"))]
  pub published_at: OffsetDateTime,
  pub ip: Option<String>,
  pub user_agent: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct AdminActionLogView {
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

#[derive(Debug, Serialize, Deserialize, Clone)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct AdminSameIpResponse {
  pub users: Vec<crate::LocalUserView>,
  pub next_page: Option<PaginationCursor>,
  pub prev_page: Option<PaginationCursor>,
  pub total: i64,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct AdminSameIp {
  pub page_cursor: Option<PaginationCursor>,
  pub limit: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct AdminSecurityLogs {
  pub target_person_id: Option<PersonId>,
  pub action: Option<AdminActionKind>,
  pub page_cursor: Option<PaginationCursor>,
  pub limit: Option<i64>,
}

/// Parse a single address or CIDR range used by an admin user filter.
pub fn parse_ip_net(value: &str) -> Option<IpNet> {
  let value = value.trim();
  if let Ok(ip) = IpAddr::from_str(value) {
    return Some(IpNet::from(ip));
  }
  IpNet::from_str(value).ok()
}
