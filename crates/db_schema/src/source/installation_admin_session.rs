use chrono::{DateTime, Utc};
use lemmy_db_schema_file::schema::installation_admin_session;
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[cfg_attr(
  feature = "full",
  derive(diesel::Queryable, diesel::Selectable, diesel::Identifiable)
)]
#[cfg_attr(feature = "full", diesel(table_name = installation_admin_session))]
pub struct InstallationAdminSession {
  pub id: i64,
  pub admin_id: i64,
  pub jti: String,
  pub created_at: DateTime<Utc>,
  pub expires_at: DateTime<Utc>,
  pub revoked_at: Option<DateTime<Utc>>,
  pub ip: Option<String>,
  pub user_agent: Option<String>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "full", derive(diesel::Insertable))]
#[cfg_attr(feature = "full", diesel(table_name = installation_admin_session))]
pub struct InstallationAdminSessionInsertForm {
  pub admin_id: i64,
  pub jti: String,
  pub expires_at: DateTime<Utc>,
  pub ip: Option<String>,
  pub user_agent: Option<String>,
}
