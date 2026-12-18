use chrono::{DateTime, Utc};
use lemmy_db_schema_file::schema::installation_setting;
use serde::{Deserialize, Serialize};

pub const SETTING_SMTP_CONNECTION: &str = "smtp_connection";
pub const SETTING_SMTP_FROM_ADDRESS: &str = "smtp_from_address";

pub fn is_allowed_setting_key(key: &str) -> bool {
  matches!(key, SETTING_SMTP_CONNECTION | SETTING_SMTP_FROM_ADDRESS)
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[cfg_attr(
  feature = "full",
  derive(diesel::Queryable, diesel::Selectable, diesel::Identifiable)
)]
#[cfg_attr(feature = "full", diesel(table_name = installation_setting))]
#[cfg_attr(feature = "full", diesel(primary_key(key)))]
pub struct InstallationSetting {
  pub key: String,
  pub value: String,
  pub updated_by: Option<i64>,
  pub updated_at: DateTime<Utc>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "full", derive(diesel::Insertable, diesel::AsChangeset))]
#[cfg_attr(feature = "full", diesel(table_name = installation_setting))]
pub struct InstallationSettingForm {
  pub key: String,
  pub value: String,
  pub updated_by: Option<i64>,
  pub updated_at: DateTime<Utc>,
}
