use crate::SiteView;
use chrono::{DateTime, Utc};
use lemmy_db_schema::source::{
  installation_admin::InstallationAdmin,
  installation_instance_denylist::InstallationInstanceDenylist,
  media::{MediaDeletionQueueRow, MediaObject},
  removed_site::RemovedSite,
};
use lemmy_db_schema_file::{
  InstanceId,
  enums::RegistrationMode,
  newtypes::{LocalSiteId, SiteId},
};
use lemmy_diesel_utils::{pagination::PaginationCursor, sensitive::SensitiveString};
use serde::{Deserialize, Serialize};
use serde_with::skip_serializing_none;

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationAdminLogin {
  pub username: String,
  pub password: SensitiveString,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationAdminLoginResponse {
  pub jwt: SensitiveString,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationAdminView {
  pub id: i64,
  pub username: String,
  pub created_at: DateTime<Utc>,
  pub updated_at: Option<DateTime<Utc>>,
}

impl From<InstallationAdmin> for InstallationAdminView {
  fn from(admin: InstallationAdmin) -> Self {
    Self {
      id: admin.id,
      username: admin.username,
      created_at: admin.created_at,
      updated_at: admin.updated_at,
    }
  }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationAdminCreate {
  pub username: String,
  pub password: SensitiveString,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationAdminPasswordChange {
  pub current_password: SensitiveString,
  pub new_password: SensitiveString,
  pub new_password_verify: SensitiveString,
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
#[serde(rename_all = "snake_case")]
pub enum InstallationSiteStatus {
  Active,
  Disabled,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationSiteView {
  pub id: LocalSiteId,
  pub site_id: SiteId,
  pub instance_id: InstanceId,
  pub hostname: String,
  pub site_name: String,
  pub status: InstallationSiteStatus,
  pub published_at: DateTime<Utc>,
  pub updated_at: Option<DateTime<Utc>>,
  pub federation_enabled: bool,
  pub registration_mode: RegistrationMode,
  pub local_users: i32,
  pub local_posts: i32,
  pub local_comments: i32,
  pub local_communities: i32,
  pub smtp_configured: bool,
  pub smtp_from_address: Option<String>,
}

impl From<SiteView> for InstallationSiteView {
  fn from(view: SiteView) -> Self {
    let local_site = view.local_site;
    Self {
      id: local_site.id,
      site_id: view.site.id,
      instance_id: view.site.instance_id,
      hostname: local_site.hostname,
      site_name: view.site.name,
      status: if local_site.disabled {
        InstallationSiteStatus::Disabled
      } else {
        InstallationSiteStatus::Active
      },
      published_at: local_site.published_at,
      updated_at: local_site.updated_at,
      federation_enabled: local_site.federation_enabled,
      registration_mode: local_site.registration_mode,
      local_users: local_site.local_users,
      local_posts: local_site.local_posts,
      local_comments: local_site.local_comments,
      local_communities: local_site.local_communities,
      smtp_configured: local_site.smtp_connection.is_some(),
      smtp_from_address: local_site.smtp_from_address,
    }
  }
}

#[skip_serializing_none]
#[derive(Debug, Serialize, Deserialize, Clone)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationCreateSite {
  pub hostname: String,
  pub site_name: String,
  pub admin_username: String,
  pub admin_password: SensitiveString,
  pub admin_email: Option<String>,
  pub smtp_connection: Option<SensitiveString>,
  pub smtp_from_address: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationChangeHostname {
  pub hostname: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationRemovedSiteView {
  pub hostname: String,
  pub removed_at: DateTime<Utc>,
}

impl From<RemovedSite> for InstallationRemovedSiteView {
  fn from(site: RemovedSite) -> Self {
    Self {
      hostname: site.hostname,
      removed_at: site.removed_at,
    }
  }
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
#[serde(rename_all = "snake_case")]
pub enum InstallationSettingSource {
  Site,
  Database,
  Config,
  Unset,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationEmailSettingsView {
  pub smtp_connection_configured: bool,
  pub smtp_connection_source: InstallationSettingSource,
  pub smtp_from_address: Option<String>,
  pub smtp_from_address_source: InstallationSettingSource,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationSiteEmailOverrideView {
  pub local_site_id: LocalSiteId,
  pub hostname: String,
  pub smtp_connection_configured: bool,
  pub smtp_from_address: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationStartupSettingsView {
  pub bind: String,
  pub port: u16,
  pub tls_enabled: bool,
  pub pictrs_configured: bool,
  pub s3_configured: bool,
  pub federation_worker_concurrency: i8,
  pub json_logging: bool,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationSettingsView {
  pub email: InstallationEmailSettingsView,
  pub site_email_overrides: Vec<InstallationSiteEmailOverrideView>,
  pub startup: InstallationStartupSettingsView,
}

fn deserialize_double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
  D: serde::Deserializer<'de>,
  T: serde::Deserialize<'de>,
{
  Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationEmailSettingsUpdate {
  #[serde(default, deserialize_with = "deserialize_double_option")]
  pub smtp_connection: Option<Option<SensitiveString>>,
  #[serde(default, deserialize_with = "deserialize_double_option")]
  pub smtp_from_address: Option<Option<String>>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationSiteEmailUpdate {
  #[serde(default, deserialize_with = "deserialize_double_option")]
  pub smtp_connection: Option<Option<SensitiveString>>,
  #[serde(default, deserialize_with = "deserialize_double_option")]
  pub smtp_from_address: Option<Option<String>>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationDenylistCreate {
  pub domain: String,
  pub reason: String,
  pub expires_at: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationDenylistEntryView {
  pub id: i32,
  pub domain: String,
  pub reason: String,
  pub expires_at: Option<DateTime<Utc>>,
  pub expired: bool,
  pub created_by: Option<i64>,
  pub created_at: DateTime<Utc>,
  pub updated_at: Option<DateTime<Utc>>,
}

impl From<InstallationInstanceDenylist> for InstallationDenylistEntryView {
  fn from(entry: InstallationInstanceDenylist) -> Self {
    let expired = entry
      .expires_at
      .is_some_and(|expires_at| expires_at <= Utc::now());
    Self {
      id: entry.id,
      domain: entry.domain,
      reason: entry.reason,
      expires_at: entry.expires_at,
      expired,
      created_by: entry.created_by,
      created_at: entry.created_at,
      updated_at: entry.updated_at,
    }
  }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationMediaDeletionView {
  pub media_id: i64,
  pub alias: String,
  pub content_hash: String,
  pub size_bytes: i64,
  pub width: i32,
  pub height: i32,
  pub content_type: String,
  pub queued_at: DateTime<Utc>,
  pub attempts: i32,
  pub last_attempt_at: Option<DateTime<Utc>>,
  pub last_error: Option<String>,
}

impl From<(MediaObject, MediaDeletionQueueRow)> for InstallationMediaDeletionView {
  fn from((media, queue): (MediaObject, MediaDeletionQueueRow)) -> Self {
    Self {
      media_id: media.id,
      alias: media.canonical_pictrs_alias,
      content_hash: media.content_hash,
      size_bytes: media.size_bytes,
      width: media.width,
      height: media.height,
      content_type: media.content_type,
      queued_at: queue.queued_at,
      attempts: queue.attempts,
      last_attempt_at: queue.last_attempt_at,
      last_error: queue.last_error,
    }
  }
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationMediaRetryRequest {
  pub media_ids: Option<Vec<i64>>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationMediaRetryResponse {
  pub attempted: usize,
  pub deleted: usize,
  pub failed: usize,
  pub remaining: usize,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationAuditLogParams {
  pub page_cursor: Option<PaginationCursor>,
  pub limit: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct InstallationMediaDeletionParams {
  pub page_cursor: Option<PaginationCursor>,
  pub limit: Option<i64>,
}

#[cfg(feature = "full")]
mod impls {
  use super::*;
  use crate::SiteView;
  use diesel::{ExpressionMethods, JoinOnDsl, QueryDsl, SelectableHelper};
  use diesel_async::RunQueryDsl;
  use i_love_jesus::SortDirection;
  use lemmy_db_schema::{source::media::media_object_keys, utils::limit_fetch};
  use lemmy_db_schema_file::schema::{media_deletion_queue, media_object};
  use lemmy_diesel_utils::{
    connection::get_conn,
    pagination::{CursorData, PagedResponse, PaginationCursorConversion, paginate_response},
  };
  use lemmy_utils::error::{LemmyErrorExt, LemmyErrorType, LemmyResult};

  impl InstallationSiteView {
    pub async fn list(
      pool: &mut lemmy_diesel_utils::connection::DbPool<'_>,
    ) -> LemmyResult<Vec<Self>> {
      Ok(
        SiteView::read_all(pool)
          .await?
          .into_iter()
          .map(Into::into)
          .collect(),
      )
    }

    pub async fn read(
      pool: &mut lemmy_diesel_utils::connection::DbPool<'_>,
      local_site_id: LocalSiteId,
    ) -> LemmyResult<Self> {
      SiteView::read_by_id(pool, local_site_id)
        .await
        .map(Into::into)
        .map_err(|_error| LemmyErrorType::NotFound.into())
    }
  }

  impl InstallationRemovedSiteView {
    pub async fn list(
      pool: &mut lemmy_diesel_utils::connection::DbPool<'_>,
    ) -> LemmyResult<Vec<Self>> {
      Ok(
        RemovedSite::list_all(pool)
          .await?
          .into_iter()
          .map(Into::into)
          .collect(),
      )
    }
  }

  impl InstallationSiteEmailOverrideView {
    pub async fn list(
      pool: &mut lemmy_diesel_utils::connection::DbPool<'_>,
    ) -> LemmyResult<Vec<Self>> {
      Ok(
        SiteView::read_all(pool)
          .await?
          .into_iter()
          .filter_map(|view| {
            let local_site = view.local_site;
            if local_site.smtp_connection.is_some() || local_site.smtp_from_address.is_some() {
              Some(Self {
                local_site_id: local_site.id,
                hostname: local_site.hostname,
                smtp_connection_configured: local_site.smtp_connection.is_some(),
                smtp_from_address: local_site.smtp_from_address,
              })
            } else {
              None
            }
          })
          .collect(),
      )
    }
  }

  impl PaginationCursorConversion for InstallationMediaDeletionView {
    type PaginatedType = MediaObject;

    fn to_cursor(&self) -> CursorData {
      CursorData::new_plain(self.alias.clone())
    }

    async fn from_cursor(
      cursor: CursorData,
      pool: &mut lemmy_diesel_utils::connection::DbPool<'_>,
    ) -> LemmyResult<Self::PaginatedType> {
      MediaObject::read_by_alias(pool, &cursor.plain())
        .await?
        .ok_or(LemmyErrorType::NotFound.into())
    }
  }

  impl InstallationMediaDeletionView {
    pub async fn list(
      pool: &mut lemmy_diesel_utils::connection::DbPool<'_>,
      page_cursor: Option<PaginationCursor>,
      limit: Option<i64>,
    ) -> LemmyResult<PagedResponse<Self>> {
      let limit = limit_fetch(limit, None)?;
      let query = media_object::table
        .inner_join(
          media_deletion_queue::table.on(media_object::id.eq(media_deletion_queue::media_id)),
        )
        .select((MediaObject::as_select(), MediaDeletionQueueRow::as_select()))
        .limit(limit)
        .into_boxed();
      let paginated_query = Self::paginate(query, &page_cursor, SortDirection::Asc, pool)
        .await?
        .then_order_by(media_object_keys::canonical_pictrs_alias);
      let conn = &mut get_conn(pool).await?;
      let rows = paginated_query
        .load::<(MediaObject, MediaDeletionQueueRow)>(conn)
        .await
        .with_lemmy_type(LemmyErrorType::NotFound)?;
      let items = rows.into_iter().map(Into::into).collect();
      paginate_response(items, limit, page_cursor)
    }
  }
}
