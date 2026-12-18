use chrono::{DateTime, Utc};
use lemmy_db_schema_file::schema::removed_site;
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[cfg_attr(
  feature = "full",
  derive(diesel::Queryable, diesel::Selectable, diesel::Identifiable)
)]
#[cfg_attr(feature = "full", diesel(table_name = removed_site))]
#[cfg_attr(feature = "full", diesel(primary_key(hostname)))]
#[cfg_attr(feature = "full", diesel(check_for_backend(diesel::pg::Pg)))]
pub struct RemovedSite {
  pub hostname: String,
  pub removed_at: DateTime<Utc>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "full", derive(diesel::Insertable))]
#[cfg_attr(feature = "full", diesel(table_name = removed_site))]
pub struct RemovedSiteInsertForm {
  pub hostname: String,
  pub removed_at: DateTime<Utc>,
}
