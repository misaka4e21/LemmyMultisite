use chrono::{DateTime, Utc};
use lemmy_db_schema_file::schema::installation_instance_denylist;
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[cfg_attr(
  feature = "full",
  derive(diesel::Queryable, diesel::Selectable, diesel::Identifiable)
)]
#[cfg_attr(feature = "full", diesel(table_name = installation_instance_denylist))]
pub struct InstallationInstanceDenylist {
  pub id: i32,
  pub domain: String,
  pub reason: String,
  pub expires_at: Option<DateTime<Utc>>,
  pub created_by: Option<i64>,
  pub created_at: DateTime<Utc>,
  pub updated_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "full", derive(diesel::Insertable))]
#[cfg_attr(feature = "full", diesel(table_name = installation_instance_denylist))]
pub struct InstallationInstanceDenylistInsertForm {
  pub domain: String,
  pub reason: String,
  pub expires_at: Option<DateTime<Utc>>,
  pub created_by: Option<i64>,
}
