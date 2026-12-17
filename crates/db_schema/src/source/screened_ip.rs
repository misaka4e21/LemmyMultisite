use ipnet::IpNet;
#[cfg(feature = "full")]
use lemmy_db_schema_file::schema::screened_ip;
use lemmy_db_schema_file::{enums::ScreenedIpAction, newtypes::LocalSiteId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "full", derive(Queryable, Selectable, Identifiable))]
#[cfg_attr(feature = "full", diesel(table_name = screened_ip))]
#[cfg_attr(feature = "full", diesel(primary_key(id)))]
#[cfg_attr(feature = "full", diesel(check_for_backend(diesel::pg::Pg)))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct ScreenedIp {
  pub id: i32,
  pub local_site_id: LocalSiteId,
  #[cfg_attr(feature = "ts-rs", ts(type = "string"))]
  pub ip_address: IpNet,
  pub action: ScreenedIpAction,
  pub match_count: i32,
  #[cfg_attr(feature = "ts-rs", ts(type = "string"))]
  pub last_match_at: Option<OffsetDateTime>,
  #[cfg_attr(feature = "ts-rs", ts(type = "string"))]
  pub created_at: OffsetDateTime,
  #[cfg_attr(feature = "ts-rs", ts(type = "string"))]
  pub updated_at: Option<OffsetDateTime>,
}

#[cfg_attr(feature = "full", derive(Insertable))]
#[cfg_attr(feature = "full", diesel(table_name = screened_ip))]
pub struct ScreenedIpInsertForm {
  pub local_site_id: LocalSiteId,
  pub ip_address: IpNet,
  pub action: ScreenedIpAction,
}

#[cfg_attr(feature = "full", derive(AsChangeset))]
#[cfg_attr(feature = "full", diesel(table_name = screened_ip))]
pub struct ScreenedIpUpdateForm {
  pub ip_address: Option<IpNet>,
  pub action: Option<ScreenedIpAction>,
  pub updated_at: Option<Option<OffsetDateTime>>,
}
