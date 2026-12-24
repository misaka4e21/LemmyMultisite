use chrono::{DateTime, Utc};
#[cfg(feature = "full")]
use lemmy_db_schema_file::schema::file_deletion_queue;
use lemmy_db_schema_file::{
  PersonId,
  newtypes::{FileId, LocalSiteId},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "full", derive(Queryable, Selectable, Identifiable))]
#[cfg_attr(feature = "full", diesel(table_name = lemmy_db_schema_file::schema::file_object))]
#[cfg_attr(feature = "full", diesel(check_for_backend(diesel::pg::Pg)))]
pub struct FileObject {
  pub id: FileId,
  pub content_hash: String,
  pub storage_key: String,
  pub size_bytes: i64,
  pub content_type: String,
  pub published_at: DateTime<Utc>,
}

#[derive(Clone)]
#[cfg_attr(feature = "full", derive(Insertable))]
#[cfg_attr(feature = "full", diesel(table_name = lemmy_db_schema_file::schema::file_object))]
pub struct FileObjectInsertForm {
  pub content_hash: String,
  pub storage_key: String,
  pub size_bytes: i64,
  pub content_type: String,
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "full", derive(Queryable, Selectable, Identifiable))]
#[cfg_attr(feature = "full", diesel(table_name = lemmy_db_schema_file::schema::file_reference))]
#[cfg_attr(feature = "full", diesel(check_for_backend(diesel::pg::Pg)))]
pub struct FileReference {
  pub id: i32,
  pub public_id: Uuid,
  pub local_site_id: LocalSiteId,
  pub file_id: FileId,
  pub owner_person_id: PersonId,
  pub original_filename: String,
  pub is_public: bool,
  pub published_at: DateTime<Utc>,
}

#[derive(Clone)]
#[cfg_attr(feature = "full", derive(Insertable))]
#[cfg_attr(feature = "full", diesel(table_name = lemmy_db_schema_file::schema::file_reference))]
pub struct FileReferenceInsertForm {
  pub public_id: Uuid,
  pub local_site_id: LocalSiteId,
  pub file_id: FileId,
  pub owner_person_id: PersonId,
  pub original_filename: String,
  pub is_public: bool,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "full", derive(diesel::Queryable, diesel::Selectable))]
#[cfg_attr(feature = "full", diesel(table_name = file_deletion_queue))]
#[cfg_attr(feature = "full", diesel(check_for_backend(diesel::pg::Pg)))]
pub struct FileDeletionQueueRow {
  pub storage_key: String,
  pub queued_at: DateTime<Utc>,
  pub attempts: i32,
  pub last_attempt_at: Option<DateTime<Utc>>,
  pub last_error: Option<String>,
}
