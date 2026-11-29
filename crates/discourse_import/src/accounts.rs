use anyhow::{Context, Result, anyhow, bail};
use aws_sdk_s3::{
  Client as S3Client,
  config::{Credentials, Region},
  primitives::ByteStream,
};
use chrono::{DateTime, Utc};
use diesel::{
  OptionalExtension, QueryableByName,
  sql_types::{Array, BigInt, Bool, Integer, Nullable, Text},
};
use diesel_async::{AsyncConnection, RunQueryDsl, pg::AsyncPgConnection};
use diesel_ltree::Ltree;
use lemmy_db_schema::{
  impls::discourse_import::{
    ImportedDiscussionComment, ImportedDiscussionTopic,
    completed_phase_report as read_completed_phase_report, create_imported_account,
    create_imported_bookmark, create_imported_community, create_imported_community_tag,
    create_imported_discussion_comments, create_imported_discussion_topics,
    create_imported_multi_community, create_imported_private_message, create_imported_vote,
    get_or_create_run, phase_completed, read_mapping, record_import_mappings, record_mapping,
    set_run_status, store_run_report, update_imported_person_username, update_phase,
  },
  source::{
    actor_language::SiteLanguage,
    community::{Community, CommunityInsertForm},
    community_tag::{CommunityTag, CommunityTagInsertForm, PostCommunityTag},
    file::{FileObject, FileObjectInsertForm, FileReference, FileReferenceInsertForm},
    local_user::LocalUserInsertForm,
    media::{MediaObject, MediaObjectInsertForm, MediaReference, MediaReferenceInsertForm},
    multi_community::{
      MultiCommunity, MultiCommunityEntry, MultiCommunityEntryForm, MultiCommunityInsertForm,
    },
    person::{Person, PersonInsertForm},
    post::Post,
    private_message::PrivateMessageInsertForm,
    protected_media_reference::{ProtectedMediaReference, ProtectedMediaReferenceInsertForm},
  },
  traits::ApubActor,
};
use lemmy_db_schema_file::{
  InstanceId,
  enums::TagColor,
  newtypes::{CommunityId, LocalSiteId, MultiCommunityId, PostId, PrivateMessageId, SiteId},
};
use lemmy_diesel_utils::{
  connection::{DbPool, build_db_pool, get_conn},
  dburl::DbUrl,
  traits::Crud,
};
use lemmy_utils::settings::SETTINGS;
use serde::Serialize;
use sha1::{Digest as Sha1Digest, Sha1};
use sha2::{Digest as Sha2Digest, Sha256};
use std::{
  collections::{BTreeMap, HashMap, HashSet},
  path::Path,
};
use url::Url;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AccountConflictPolicy {
  Report,
  Rename,
  Skip,
}

#[derive(Serialize)]
pub struct AccountImportReport {
  pub target_site_id: i32,
  pub source_fingerprint_sha256: String,
  pub source_user_count: u64,
  pub imported_user_count: u64,
  pub resumed_user_count: u64,
  pub skipped_user_count: u64,
  pub users_without_password_count: u64,
  pub inactive_or_unapproved_users_count: u64,
  pub suspended_users_count: u64,
  pub silenced_users_count: u64,
  pub staged_users_count: u64,
  pub privileged_users_count: u64,
  pub users_with_profile_privacy_restrictions_count: u64,
  pub conflict_policy: &'static str,
  pub import_run_status: &'static str,
  pub warnings: Vec<String>,
  pub conflicts: Vec<String>,
}

pub async fn completed_phase_report(
  site_id: i32,
  source_fingerprint: &str,
  phase: &str,
  report_key: &str,
) -> Result<Option<serde_json::Value>> {
  let target_pool = build_db_pool().map_err(convert_lemmy_error)?;
  let pool = &mut DbPool::Pool(&target_pool);
  read_completed_phase_report(
    pool,
    LocalSiteId(site_id),
    source_fingerprint,
    phase,
    report_key,
  )
  .await
  .map_err(convert_lemmy_error)
}

#[derive(Serialize)]
pub struct AccountConflictPreviewReport {
  pub target_site_id: i32,
  pub source_fingerprint_sha256: String,
  pub source_user_count: usize,
  pub conflict_policy: &'static str,
  pub unresolved_conflict_count: usize,
  pub conflicts: Vec<AccountIdentityConflict>,
}

#[derive(Serialize)]
pub struct AccountIdentityConflict {
  pub source_user_id: i32,
  pub source_username: String,
  pub username_collision: bool,
  pub resolved_username: Option<String>,
  pub source_email: Option<String>,
  pub email_collision: bool,
  pub email_action: &'static str,
  pub blocks_import: bool,
}

#[derive(QueryableByName)]
struct SourceAccountIdentity {
  #[diesel(sql_type = Integer)]
  id: i32,
  #[diesel(sql_type = Text)]
  username: String,
  #[diesel(sql_type = Nullable<Text>)]
  email: Option<String>,
}

#[derive(QueryableByName)]
struct ImportRunId {
  #[diesel(sql_type = BigInt)]
  id: i64,
}

#[derive(QueryableByName)]
struct MappedPersonName {
  #[diesel(sql_type = Text)]
  name: String,
}

#[derive(Serialize)]
pub struct CategoryImportReport {
  pub target_site_id: i32,
  pub source_fingerprint_sha256: String,
  pub source_category_count: usize,
  pub imported_community_count: usize,
  pub resumed_community_count: usize,
  pub imported_multi_community_count: usize,
  pub resumed_multi_community_count: usize,
  pub restricted_category_ids: Vec<i32>,
  pub unresolved_category_ids: Vec<i32>,
  pub import_run_status: &'static str,
}

#[derive(Serialize)]
pub struct DiscussionImportReport {
  pub target_site_id: i32,
  pub source_fingerprint_sha256: String,
  pub importer_revision: u32,
  pub source_post_count: usize,
  pub imported_topic_count: usize,
  pub imported_reply_count: usize,
  pub resumed_object_count: usize,
  pub system_author_post_count: usize,
  pub skipped_deleted_category_post_count: usize,
  pub reparented_source_post_count: usize,
  pub unresolved_source_post_ids: Vec<i32>,
  pub historical_polls: Vec<HistoricalPollReport>,
  pub import_run_status: &'static str,
}

#[derive(Serialize)]
pub struct PrivateMessageImportReport {
  pub target_site_id: i32,
  pub source_fingerprint_sha256: String,
  pub source_pm_post_count: usize,
  pub source_chat_message_count: usize,
  pub imported_pm_message_count: usize,
  pub resumed_pm_message_count: usize,
  pub unresolved_source_pm_post_ids: Vec<i32>,
  pub pairwise_group_topic_ids: Vec<i32>,
  pub pairwise_group_chat_channel_ids: Vec<i64>,
  pub unresolved_chat_message_ids: Vec<i64>,
  pub source_chat_messages_with_attachments: usize,
  pub source_chat_messages_with_structured_blocks: usize,
  pub system_sender_message_count: usize,
  pub unmapped_source_participant_count: usize,
  pub warnings: Vec<String>,
  pub import_run_status: &'static str,
}

#[derive(Serialize)]
pub struct LegacyUrlExportReport {
  pub target_site_id: i32,
  pub source_fingerprint_sha256: String,
  pub generated_entry_count: usize,
  pub unmapped_source_post_ids: Vec<i32>,
  pub import_run_status: &'static str,
}

#[derive(Serialize)]
pub struct InteractionImportReport {
  pub target_site_id: i32,
  pub source_fingerprint_sha256: String,
  pub importer_revision: u32,
  pub source_active_like_count: usize,
  pub skipped_deleted_category_like_count: usize,
  pub imported_vote_count: usize,
  pub resumed_vote_count: usize,
  pub source_bookmark_count: usize,
  pub imported_bookmark_count: usize,
  pub resumed_bookmark_count: usize,
  pub unsupported_bookmark_count: usize,
  pub unsupported_action_count: usize,
  pub skipped_deleted_category_bookmark_count: usize,
  pub skipped_unmapped_actor_like_ids: Vec<i64>,
  pub skipped_unmapped_actor_bookmark_ids: Vec<i64>,
  pub unresolved_like_action_ids: Vec<i64>,
  pub unresolved_bookmark_ids: Vec<i64>,
  pub unresolved_interaction_ids: Vec<i64>,
  pub import_run_status: &'static str,
}

#[derive(Serialize)]
pub struct TagImportReport {
  pub target_site_id: i32,
  pub source_fingerprint_sha256: String,
  pub source_topic_tag_count: usize,
  pub imported_tag_count: usize,
  pub resumed_tag_count: usize,
  pub imported_post_tag_count: usize,
  pub unresolved_topic_ids: Vec<i32>,
  pub import_run_status: &'static str,
}

#[derive(Serialize)]
pub struct MediaImportReport {
  pub target_site_id: i32,
  pub source_fingerprint_sha256: String,
  pub source_upload_count: usize,
  pub archived_upload_file_count: usize,
  pub imported_image_count: usize,
  pub resumed_image_count: usize,
  pub imported_attachment_count: usize,
  pub resumed_attachment_count: usize,
  pub retained_secure_upload_ids: Vec<i32>,
  pub retained_non_image_upload_ids: Vec<i32>,
  pub retained_upload_manifest: Vec<RetainedUpload>,
  pub missing_archive_upload_ids: Vec<i32>,
  pub invalid_upload_ids: Vec<i32>,
  pub unresolved_content_source_post_ids: Vec<i32>,
  pub unresolved_private_message_source_post_ids: Vec<i32>,
  pub unresolved_protected_upload_ids: Vec<i32>,
  pub rewritten_avatar_count: usize,
  pub unresolved_avatar_source_user_ids: Vec<i32>,
  pub rewritten_category_icon_count: usize,
  pub rewritten_category_banner_count: usize,
  pub unresolved_category_image_ids: Vec<i32>,
  pub rewritten_source_post_count: usize,
  pub rewritten_media_reference_count: usize,
  pub import_run_status: &'static str,
}

#[derive(Serialize)]
pub struct ImportValidationReport {
  pub target_site_id: i32,
  pub source_fingerprint_sha256: String,
  pub source_counts: BTreeMap<String, i64>,
  pub mapped_counts: BTreeMap<String, i64>,
  pub archived_upload_file_count: usize,
  pub invalid_target_reference_counts: BTreeMap<String, i64>,
  pub blocking_reasons: Vec<String>,
  pub import_run_status: &'static str,
}

#[derive(Serialize)]
pub struct HistoricalPollReport {
  pub source_poll_id: i64,
  pub source_post_id: i64,
  pub prompt: String,
  pub status: i32,
  pub results_visibility: i32,
  pub is_closed: bool,
  pub show_public_results: bool,
  pub options: Vec<HistoricalPollOption>,
}

#[derive(Serialize)]
pub struct HistoricalPollOption {
  pub source_option_id: i64,
  pub label: String,
  pub votes: Vec<HistoricalPollVote>,
}

#[derive(Serialize)]
pub struct HistoricalPollVote {
  pub source_user_id: Option<i64>,
  pub rank: i32,
  pub created_at: DateTime<Utc>,
}

#[derive(Serialize)]
pub struct RetainedUpload {
  pub source_upload_id: i32,
  pub original_filename: String,
  pub source_url: String,
  pub archive_member: Option<String>,
  pub filesize_bytes: i64,
  pub reason: &'static str,
}

#[derive(QueryableByName)]
struct SourceUser {
  #[diesel(sql_type = Integer)]
  id: i32,
  #[diesel(sql_type = Text)]
  username: String,
  #[diesel(sql_type = Nullable<Text>)]
  display_name: Option<String>,
  #[diesel(sql_type = Nullable<Text>)]
  bio: Option<String>,
  #[diesel(sql_type = Nullable<Text>)]
  location: Option<String>,
  #[diesel(sql_type = Nullable<Text>)]
  website: Option<String>,
  #[diesel(sql_type = Nullable<Bool>)]
  allow_private_messages: Option<bool>,
  #[diesel(sql_type = Nullable<Bool>)]
  external_links_in_new_tab: Option<bool>,
  #[diesel(sql_type = Nullable<Bool>)]
  hide_profile_and_presence: Option<bool>,
  #[diesel(sql_type = Nullable<Bool>)]
  hide_profile: Option<bool>,
  #[diesel(sql_type = Nullable<Bool>)]
  hide_presence: Option<bool>,
  #[diesel(sql_type = diesel::sql_types::Timestamptz)]
  created_at: DateTime<Utc>,
  #[diesel(sql_type = Nullable<diesel::sql_types::Timestamptz>)]
  updated_at: Option<DateTime<Utc>>,
  #[diesel(sql_type = Nullable<Text>)]
  email: Option<String>,
  #[diesel(sql_type = Nullable<Text>)]
  password_hash: Option<String>,
  #[diesel(sql_type = Nullable<Text>)]
  password_salt: Option<String>,
  #[diesel(sql_type = Nullable<Text>)]
  password_algorithm: Option<String>,
  #[diesel(sql_type = Bool)]
  active: bool,
  #[diesel(sql_type = Bool)]
  approved: bool,
  #[diesel(sql_type = Bool)]
  admin: bool,
  #[diesel(sql_type = Nullable<diesel::sql_types::Timestamptz>)]
  suspended_till: Option<DateTime<Utc>>,
  #[diesel(sql_type = Nullable<diesel::sql_types::Timestamptz>)]
  silenced_till: Option<DateTime<Utc>>,
  #[diesel(sql_type = Bool)]
  staged: bool,
  #[diesel(sql_type = Nullable<Bool>)]
  moderator: Option<bool>,
}

#[derive(QueryableByName)]
struct TargetSite {
  #[diesel(sql_type = Integer)]
  site_id: i32,
  #[diesel(sql_type = Integer)]
  instance_id: i32,
  #[diesel(sql_type = Integer)]
  system_account: i32,
  #[diesel(sql_type = Text)]
  hostname: String,
  #[diesel(sql_type = Bool)]
  federation_enabled: bool,
  #[diesel(sql_type = Bool)]
  file_upload_disabled: bool,
  #[diesel(sql_type = BigInt)]
  file_max_upload_size_bytes: i64,
  #[diesel(sql_type = Array<Text>)]
  file_allowed_mime_types: Vec<String>,
}

#[derive(QueryableByName, Clone)]
struct SourceCategory {
  #[diesel(sql_type = Integer)]
  id: i32,
  #[diesel(sql_type = Text)]
  name: String,
  #[diesel(sql_type = Nullable<Text>)]
  slug: Option<String>,
  #[diesel(sql_type = Nullable<Text>)]
  description: Option<String>,
  #[diesel(sql_type = Nullable<Integer>)]
  parent_category_id: Option<i32>,
  #[diesel(sql_type = diesel::sql_types::Timestamptz)]
  created_at: DateTime<Utc>,
  #[diesel(sql_type = Nullable<diesel::sql_types::Timestamptz>)]
  updated_at: Option<DateTime<Utc>>,
  #[diesel(sql_type = Bool)]
  read_restricted: bool,
  #[diesel(sql_type = Bool)]
  has_group_permissions: bool,
  #[diesel(sql_type = BigInt)]
  topic_count: i64,
}

#[derive(QueryableByName)]
struct Creator {
  #[diesel(sql_type = Integer)]
  person_id: i32,
}

struct PendingDiscussionComment {
  source_id: i32,
  topic_id: i32,
  parent_source_id: Option<i32>,
  creator_id: i32,
  post_id: Option<i32>,
  community_id: i32,
  content: String,
  published_at: DateTime<Utc>,
  updated_at: Option<DateTime<Utc>>,
  deleted: bool,
  ap_id: String,
}

struct PendingDiscussionTopic {
  source_topic_id: i32,
  source_post_id: i32,
  name: String,
  creator_id: i32,
  community_id: i32,
  body: String,
  locked: bool,
  published_at: DateTime<Utc>,
  updated_at: Option<DateTime<Utc>>,
  deleted: bool,
  ap_id: String,
}

fn resolve_importable_parent_source_id(
  topic_id: i32,
  reply_to_post_number: Option<i32>,
  source_posts_by_location: &HashMap<(i32, i32), SourceDiscussionParent>,
) -> Option<i32> {
  let mut post_number = reply_to_post_number.unwrap_or(1);
  let mut visited = HashSet::new();
  while post_number > 1 {
    let parent = source_posts_by_location.get(&(topic_id, post_number))?;
    if parent.post_number == 1 || matches!(parent.post_type, 1 | 2) {
      return Some(parent.id);
    }
    if !visited.insert(parent.id) {
      return None;
    }
    post_number = parent.reply_to_post_number.unwrap_or(1);
  }
  None
}

#[derive(QueryableByName)]
struct TargetDiscussionPostState {
  #[diesel(sql_type = Integer)]
  id: i32,
  #[diesel(sql_type = Integer)]
  creator_id: i32,
  #[diesel(sql_type = Integer)]
  community_id: i32,
  #[diesel(sql_type = Nullable<Integer>)]
  origin_local_site_id: Option<i32>,
}

#[derive(QueryableByName)]
struct SourceDiscussionPost {
  #[diesel(sql_type = Integer)]
  id: i32,
  #[diesel(sql_type = Integer)]
  topic_id: i32,
  #[diesel(sql_type = Integer)]
  post_number: i32,
  #[diesel(sql_type = Nullable<Integer>)]
  reply_to_post_number: Option<i32>,
  #[diesel(sql_type = Nullable<Integer>)]
  user_id: Option<i32>,
  #[diesel(sql_type = Text)]
  raw: String,
  #[diesel(sql_type = diesel::sql_types::Timestamptz)]
  created_at: DateTime<Utc>,
  #[diesel(sql_type = Nullable<diesel::sql_types::Timestamptz>)]
  updated_at: Option<DateTime<Utc>>,
  #[diesel(sql_type = Bool)]
  deleted: bool,
  #[diesel(sql_type = Bool)]
  topic_deleted: bool,
  #[diesel(sql_type = Nullable<Text>)]
  title: Option<String>,
  #[diesel(sql_type = Nullable<Integer>)]
  category_id: Option<i32>,
  #[diesel(sql_type = Nullable<Bool>)]
  topic_closed: Option<bool>,
}

#[derive(QueryableByName)]
struct SourceDiscussionRelation {
  #[diesel(sql_type = Integer)]
  id: i32,
  #[diesel(sql_type = Integer)]
  topic_id: i32,
  #[diesel(sql_type = Nullable<Integer>)]
  user_id: Option<i32>,
  #[diesel(sql_type = Nullable<Integer>)]
  category_id: Option<i32>,
  #[diesel(sql_type = Integer)]
  post_number: i32,
  #[diesel(sql_type = Nullable<Integer>)]
  reply_to_post_number: Option<i32>,
}

#[derive(QueryableByName)]
struct SourceCategoryLink {
  #[diesel(sql_type = Integer)]
  id: i32,
  #[diesel(sql_type = Nullable<Integer>)]
  parent_category_id: Option<i32>,
}

#[derive(QueryableByName)]
struct TargetMultiCommunityEntry {
  #[diesel(sql_type = Integer)]
  multi_community_id: i32,
  #[diesel(sql_type = Integer)]
  community_id: i32,
}

/// Read-only preflight for username and primary-email collisions against one target site.
pub async fn preview_account_conflicts(
  source_database_url: &str,
  site_id: i32,
  source_fingerprint: &str,
  conflict_policy: AccountConflictPolicy,
) -> Result<AccountConflictPreviewReport> {
  let mut source = AsyncPgConnection::establish(source_database_url)
    .await
    .context("failed to connect to the restored Discourse source database")?;
  let target_pool = build_db_pool().map_err(convert_lemmy_error)?;
  let pool = &mut DbPool::Pool(&target_pool);
  let site_id = LocalSiteId(site_id);
  load_target_site(pool, site_id).await?;

  let run = diesel::sql_query(
    "SELECT id FROM discourse_import_run \
     WHERE local_site_id = $1 AND source_fingerprint_sha256 = $2",
  )
  .bind::<Integer, _>(site_id.0)
  .bind::<Text, _>(source_fingerprint)
  .get_result::<ImportRunId>(&mut get_conn(pool).await?)
  .await
  .optional()
  .context("failed to inspect an existing import run for preview")?;
  let mut reserved_names = HashSet::new();
  let mut conflicts = Vec::new();
  let mut unresolved_conflict_count = 0;
  let mut source_user_count = 0;
  let mut last_id = 0_i32;
  loop {
    let identities = diesel::sql_query(
      "SELECT u.id, u.username, ue.email FROM users u \
       LEFT JOIN user_emails ue ON ue.user_id = u.id AND ue.primary = TRUE \
       WHERE u.id > $1 ORDER BY u.id LIMIT 500",
    )
    .bind::<Integer, _>(last_id)
    .load::<SourceAccountIdentity>(&mut source)
    .await
    .context("failed to read source account identities for preview")?;
    if identities.is_empty() {
      break;
    }
    for identity in identities {
      last_id = identity.id;
      source_user_count += 1;
      if let Some(run) = &run
        && read_mapping(pool, run.id, "user", &identity.id.to_string())
          .await
          .map_err(convert_lemmy_error)?
          .is_some()
      {
        reserved_names.insert(username_reservation_key(&identity.username));
        continue;
      }

      let source_username = identity.username.clone();
      let username_collision =
        username_taken(pool, site_id, &source_username, &reserved_names).await?;
      let resolved_username = (!username_collision).then_some(source_username.clone());
      if let Some(name) = &resolved_username {
        reserved_names.insert(username_reservation_key(name));
      }
      let email_collision = match identity.email.as_deref() {
        Some(email) => email_taken(pool, site_id, email).await?,
        None => false,
      };
      let blocks_import = username_collision
        || (email_collision && !matches!(conflict_policy, AccountConflictPolicy::Rename));
      if blocks_import {
        unresolved_conflict_count += 1;
      }
      if username_collision || email_collision {
        conflicts.push(AccountIdentityConflict {
          source_user_id: identity.id,
          source_username: identity.username,
          username_collision,
          resolved_username,
          source_email: identity.email.clone(),
          email_collision,
          email_action: if email_collision
            && matches!(conflict_policy, AccountConflictPolicy::Rename)
          {
            "omit_conflicting_email"
          } else if identity.email.is_some() {
            "keep_source_email"
          } else {
            "no_source_email"
          },
          blocks_import,
        });
      }
    }
  }

  Ok(AccountConflictPreviewReport {
    target_site_id: site_id.0,
    source_fingerprint_sha256: source_fingerprint.to_string(),
    source_user_count,
    conflict_policy: match conflict_policy {
      AccountConflictPolicy::Report => "report",
      AccountConflictPolicy::Rename => "rename",
      AccountConflictPolicy::Skip => "skip",
    },
    unresolved_conflict_count,
    conflicts,
  })
}

pub async fn import_accounts(
  source_database_url: &str,
  site_id: i32,
  source_fingerprint: &str,
  discourse_version: &str,
  schema_version: i64,
  conflict_policy: AccountConflictPolicy,
) -> Result<AccountImportReport> {
  let mut source = AsyncPgConnection::establish(source_database_url)
    .await
    .context("failed to connect to the restored Discourse source database")?;
  let target_pool = build_db_pool()
    .map_err(convert_lemmy_error)
    .context("failed to build the LemmyMultisite target pool")?;
  let pool = &mut DbPool::Pool(&target_pool);
  let site_id = LocalSiteId(site_id);
  let target_site = load_target_site(pool, site_id).await?;
  if target_site.federation_enabled {
    bail!("target site federation must be disabled before importing Discourse accounts");
  }
  let protocol_and_hostname = format!(
    "{}://{}",
    SETTINGS.get_protocol_string(),
    target_site.hostname
  );

  let run = get_or_create_run(
    pool,
    site_id,
    source_fingerprint,
    discourse_version,
    schema_version,
  )
  .await
  .map_err(convert_lemmy_error)
  .context("failed to create or resume the source archive ledger")?;
  if run.status == "completed" {
    bail!("this archive has already completed for the selected target site");
  }
  set_run_status(pool, run.id, "running")
    .await
    .map_err(convert_lemmy_error)?;
  let site_languages = SiteLanguage::read(pool, SiteId(target_site.site_id))
    .await
    .map_err(convert_lemmy_error)?;
  let mut report = AccountImportReport {
    target_site_id: site_id.0,
    source_fingerprint_sha256: source_fingerprint.to_string(),
    source_user_count: 0,
    imported_user_count: 0,
    resumed_user_count: 0,
    skipped_user_count: 0,
    users_without_password_count: 0,
    inactive_or_unapproved_users_count: 0,
    suspended_users_count: 0,
    silenced_users_count: 0,
    staged_users_count: 0,
    privileged_users_count: 0,
    users_with_profile_privacy_restrictions_count: 0,
    conflict_policy: match conflict_policy {
      AccountConflictPolicy::Report => "report",
      AccountConflictPolicy::Rename => "rename",
      AccountConflictPolicy::Skip => "skip",
    },
    import_run_status: "running",
    warnings: Vec::new(),
    conflicts: Vec::new(),
  };
  let mut last_id = 0_i32;
  let mut reserved_names = HashSet::new();
  loop {
    let batch = diesel::sql_query(
      "SELECT u.id, u.username, u.name AS display_name, up.bio_raw AS bio, \
       up.location, up.website, \
       uo.allow_private_messages, uo.external_links_in_new_tab, \
       uo.hide_profile_and_presence, uo.hide_profile, uo.hide_presence, \
       u.created_at AT TIME ZONE 'UTC' AS created_at, \
       u.updated_at AT TIME ZONE 'UTC' AS updated_at, ue.email, \
       upw.password_hash, upw.password_salt, upw.password_algorithm, \
       u.active, u.approved, u.admin, u.suspended_till AT TIME ZONE 'UTC' AS suspended_till, \
       u.silenced_till AT TIME ZONE 'UTC' AS silenced_till, u.staged, u.moderator \
       FROM users u LEFT JOIN user_profiles up ON up.user_id = u.id \
       LEFT JOIN user_options uo ON uo.user_id = u.id \
       LEFT JOIN user_emails ue ON ue.user_id = u.id AND ue.primary = TRUE \
       LEFT JOIN user_passwords upw ON upw.user_id = u.id AND upw.password_expired_at IS NULL \
       WHERE u.id > $1 ORDER BY u.id LIMIT 500",
    )
    .bind::<Integer, _>(last_id)
    .load::<SourceUser>(&mut source)
    .await
    .context("failed to read users from the restored Discourse database")?;
    if batch.is_empty() {
      break;
    }
    for user in batch {
      last_id = user.id;
      report.source_user_count += 1;
      if !user.active || !user.approved {
        report.inactive_or_unapproved_users_count += 1;
        report.warnings.push(format!(
          "user {} was inactive or unapproved in Discourse; the imported person is marked deleted so login remains blocked independently of target-site settings",
          user.id
        ));
      }
      if user.suspended_till.is_some_and(|until| until > Utc::now()) {
        report.suspended_users_count += 1;
        report.warnings.push(format!(
          "user {} was suspended in Discourse; Lemmy has no temporary local-user suspension, so review target account access",
          user.id
        ));
      }
      if user.silenced_till.is_some_and(|until| until > Utc::now()) {
        report.silenced_users_count += 1;
        report.warnings.push(format!(
          "user {} was silenced in Discourse; Lemmy has no equivalent posting restriction",
          user.id
        ));
      }
      if user.staged {
        report.staged_users_count += 1;
        report.warnings.push(format!(
          "user {} was a staged Discourse account; review whether it should remain usable",
          user.id
        ));
      }
      if user.admin || user.moderator.unwrap_or(false) {
        report.privileged_users_count += 1;
        report.warnings.push(format!(
          "user {} had a Discourse admin or moderator role; no Lemmy privileges were granted",
          user.id
        ));
      }
      if user.hide_profile_and_presence.unwrap_or(false)
        || user.hide_profile.unwrap_or(false)
        || user.hide_presence.unwrap_or(false)
      {
        report.users_with_profile_privacy_restrictions_count += 1;
        report.warnings.push(format!(
          "user {} hid profile details or presence in Discourse; Lemmy has no equivalent local-user visibility setting",
          user.id
        ));
      }
      if let Some(target_id) = read_mapping(pool, run.id, "user", &user.id.to_string())
        .await
        .map_err(convert_lemmy_error)?
      {
        let current_username = read_mapped_person_name(pool, target_id).await?;
        if current_username != user.username {
          update_mapped_person_username(
            pool,
            site_id,
            target_id,
            &user.username,
            &protocol_and_hostname,
          )
          .await?;
        }
        reserved_names.insert(username_reservation_key(&user.username));
        report.resumed_user_count += 1;
        update_phase(
          pool,
          run.id,
          "users",
          Some(&user.id.to_string()),
          "running",
          (report.imported_user_count + report.resumed_user_count + report.skipped_user_count)
            as i64,
        )
        .await
        .map_err(convert_lemmy_error)?;
        continue;
      }
      let candidate = match resolve_username(pool, site_id, &user.username, &reserved_names).await?
      {
        Some(name) => name,
        None => {
          report.skipped_user_count += 1;
          report.conflicts.push(format!(
            "user {} username {:?} conflicts with an existing account",
            user.id, user.username
          ));
          continue;
        }
      };
      let email = match user.email.as_deref() {
        Some(value) if email_taken(pool, site_id, value).await? => match conflict_policy {
          AccountConflictPolicy::Rename => {
            report.conflicts.push(format!(
              "user {} email was omitted because it conflicts with a target account",
              user.id
            ));
            None
          }
          AccountConflictPolicy::Report | AccountConflictPolicy::Skip => {
            report.skipped_user_count += 1;
            report.conflicts.push(format!(
              "user {} email conflicts with a target account",
              user.id
            ));
            continue;
          }
        },
        Some(value) => Some(value.to_lowercase()),
        None => None,
      };
      let password_verifier = match (
        user.password_algorithm.as_deref(),
        user.password_salt.as_deref(),
        user.password_hash.as_deref(),
      ) {
        (Some(algorithm), Some(salt), Some(digest)) => {
          lemmy_db_schema::impls::password::encode_discourse_pbkdf2_verifier(
            algorithm, salt, digest,
          )
        }
        _ => None,
      };
      if password_verifier.is_none() {
        report.users_without_password_count += 1;
        if user.password_hash.is_some()
          || user.password_salt.is_some()
          || user.password_algorithm.is_some()
        {
          report.warnings.push(format!(
            "user {} has a password verifier format unsupported by this importer; password login requires account recovery",
            user.id
          ));
        }
      }
      let keypair = activitypub_federation::http_signatures::generate_actor_keypair()
        .context("failed to generate a target actor keypair")?;
      let actor_id = Person::generate_local_actor_url(&candidate, &protocol_and_hostname)
        .map_err(convert_lemmy_error)?;
      let inbox_url: DbUrl = Url::parse(&format!("{protocol_and_hostname}/inbox"))?.into();
      let mut person_form = PersonInsertForm::new(
        candidate.clone(),
        keypair.public_key,
        InstanceId(target_site.instance_id),
      );
      // Login checks person deletion independently of target-wide registration
      // and email-verification settings, so this preserves the source account
      // gate without changing settings for existing target users.
      person_form.deleted = Some(!user.active || !user.approved);
      person_form.display_name = user.display_name;
      person_form.bio =
        merge_profile_fields(user.bio, user.location.as_deref(), user.website.as_deref());
      person_form.published_at = Some(user.created_at);
      person_form.updated_at = user.updated_at;
      person_form.ap_id = Some(actor_id);
      person_form.local = Some(true);
      person_form.private_key = Some(keypair.private_key);
      person_form.inbox_url = Some(inbox_url);
      person_form.origin_local_site_id = Some(site_id);
      let mut local_user_form = LocalUserInsertForm::new(
        lemmy_db_schema_file::PersonId(0),
        site_id,
        password_verifier,
      );
      local_user_form.email = email;
      local_user_form.email_verified = Some(local_user_form.email.is_some() && user.active);
      local_user_form.accepted_application = Some(user.approved);
      local_user_form.private_messages_enabled = Some(user.allow_private_messages.unwrap_or(true));
      local_user_form.open_links_in_new_tab = Some(user.external_links_in_new_tab.unwrap_or(false));
      create_imported_account(
        pool,
        run.id,
        &user.id.to_string(),
        site_id,
        &person_form,
        &local_user_form,
        site_languages.clone(),
      )
      .await
      .map_err(convert_lemmy_error)
      .with_context(|| format!("failed to import Discourse user {}", user.id))?;
      reserved_names.insert(username_reservation_key(&candidate));
      report.imported_user_count += 1;
      update_phase(
        pool,
        run.id,
        "users",
        Some(&user.id.to_string()),
        "running",
        (report.imported_user_count + report.resumed_user_count + report.skipped_user_count) as i64,
      )
      .await
      .map_err(convert_lemmy_error)?;
    }
  }
  // With the explicit Skip policy, unresolved accounts are intentionally omitted;
  // dependent imports can then skip objects owned by those accounts.
  let had_unresolved_users =
    report.skipped_user_count > 0 && conflict_policy != AccountConflictPolicy::Skip;
  report.import_run_status = if had_unresolved_users {
    "failed"
  } else if report.skipped_user_count > 0 {
    "completed_with_skips"
  } else {
    "completed"
  };
  update_phase(
    pool,
    run.id,
    "users",
    Some(&last_id.to_string()),
    if had_unresolved_users {
      "failed"
    } else {
      "completed"
    },
    (report.imported_user_count + report.resumed_user_count + report.skipped_user_count) as i64,
  )
  .await
  .map_err(convert_lemmy_error)?;
  let durable_report = serde_json::to_value(&report)?;
  let durable_report = serde_json::json!({"accounts": durable_report});
  store_run_report(pool, run.id, &durable_report)
    .await
    .map_err(convert_lemmy_error)?;
  set_run_status(
    pool,
    run.id,
    if had_unresolved_users {
      "failed"
    } else {
      "running"
    },
  )
  .await
  .map_err(convert_lemmy_error)?;
  Ok(report)
}

pub async fn import_categories(
  source_database_url: &str,
  site_id: i32,
  source_fingerprint: &str,
  discourse_version: &str,
  schema_version: i64,
) -> Result<CategoryImportReport> {
  let mut source = AsyncPgConnection::establish(source_database_url)
    .await
    .context("failed to connect to the restored Discourse source database")?;
  let target_pool = build_db_pool().map_err(convert_lemmy_error)?;
  let pool = &mut DbPool::Pool(&target_pool);
  let site_id = LocalSiteId(site_id);
  let target_site = load_target_site(pool, site_id).await?;
  if target_site.federation_enabled {
    bail!("target site federation must be disabled before importing Discourse categories");
  }
  let protocol_and_hostname = format!(
    "{}://{}",
    SETTINGS.get_protocol_string(),
    target_site.hostname
  );
  let run = get_or_create_run(
    pool,
    site_id,
    source_fingerprint,
    discourse_version,
    schema_version,
  )
  .await
  .map_err(convert_lemmy_error)?;
  if run.status == "completed" {
    bail!("this archive has already completed for the selected target site");
  }
  if !phase_completed(pool, run.id, "users")
    .await
    .map_err(convert_lemmy_error)?
  {
    bail!(
      "import accounts first and resolve all blocking account conflicts before importing categories"
    );
  }
  set_run_status(pool, run.id, "running")
    .await
    .map_err(convert_lemmy_error)?;

  let creator = load_multi_community_creator(pool, site_id).await?;
  let categories = diesel::sql_query(
    "SELECT c.id, c.name, c.slug, c.description, c.parent_category_id, \
     c.created_at AT TIME ZONE 'UTC' AS created_at, \
     c.updated_at AT TIME ZONE 'UTC' AS updated_at, c.read_restricted, \
     EXISTS (SELECT 1 FROM category_groups cg WHERE cg.category_id = c.id) AS has_group_permissions, \
     (SELECT count(*) FROM topics t WHERE t.category_id = c.id AND t.deleted_at IS NULL) AS topic_count \
     FROM categories c ORDER BY c.parent_category_id NULLS FIRST, c.id",
  )
  .load::<SourceCategory>(&mut source)
  .await
  .context("failed to read Discourse categories")?;
  let mut report = CategoryImportReport {
    target_site_id: site_id.0,
    source_fingerprint_sha256: source_fingerprint.to_string(),
    source_category_count: categories.len(),
    imported_community_count: 0,
    resumed_community_count: 0,
    imported_multi_community_count: 0,
    resumed_multi_community_count: 0,
    restricted_category_ids: categories
      .iter()
      .filter(|category| category.read_restricted || category.has_group_permissions)
      .map(|category| category.id)
      .collect(),
    unresolved_category_ids: Vec::new(),
    import_run_status: "running",
  };
  let child_counts = categories
    .iter()
    .filter_map(|category| category.parent_category_id)
    .fold(
      std::collections::HashMap::<i32, usize>::new(),
      |mut counts, parent| {
        *counts.entry(parent).or_default() += 1;
        counts
      },
    );
  let mut communities = std::collections::HashMap::<i32, CommunityId>::new();
  let mut reserved_community_names = HashSet::new();
  for category in &categories {
    let is_parent = child_counts.get(&category.id).copied().unwrap_or_default() > 0;
    let needs_community = !is_parent || category.topic_count > 0;
    if !needs_community {
      continue;
    }
    let source_id = category.id.to_string();
    if let Some(target_id) = read_mapping(pool, run.id, "category_community", &source_id)
      .await
      .map_err(convert_lemmy_error)?
    {
      let community = Community::read(pool, CommunityId(target_id as i32))
        .await
        .map_err(convert_lemmy_error)?;
      communities.insert(category.id, community.id);
      reserved_community_names.insert(community.name.clone());
      report.resumed_community_count += 1;
      continue;
    }
    let slug = category
      .slug
      .as_deref()
      .filter(|slug| !slug.trim().is_empty())
      .unwrap_or(&category.name);
    let name =
      resolve_community_name(pool, site_id, slug, category.id, &reserved_community_names).await?;
    let keypair = activitypub_federation::http_signatures::generate_actor_keypair()
      .context("failed to generate a community actor keypair")?;
    let actor_id = Community::generate_local_actor_url(&name, &protocol_and_hostname)
      .map_err(convert_lemmy_error)?;
    let inbox_url: DbUrl = Url::parse(&format!("{protocol_and_hostname}/inbox"))?.into();
    let mut form = CommunityInsertForm::new(
      InstanceId(target_site.instance_id),
      name.clone(),
      keypair.public_key,
    );
    form.title = Some(truncate_chars(&category.name, 50));
    form.summary = category
      .description
      .as_deref()
      .map(|summary| truncate_chars(summary, 150));
    form.published_at = Some(category.created_at);
    form.updated_at = category.updated_at;
    form.ap_id = Some(actor_id);
    form.local = Some(true);
    form.private_key = Some(keypair.private_key);
    form.inbox_url = Some(inbox_url);
    form.origin_local_site_id = Some(site_id);
    let community = create_imported_community(pool, run.id, &source_id, site_id, &form)
      .await
      .map_err(convert_lemmy_error)
      .with_context(|| format!("failed to import Discourse category {}", category.id))?;
    communities.insert(category.id, community.id);
    reserved_community_names.insert(name);
    report.imported_community_count += 1;
    update_phase(
      pool,
      run.id,
      "categories_communities",
      Some(&source_id),
      "running",
      (report.imported_community_count + report.resumed_community_count) as i64,
    )
    .await
    .map_err(convert_lemmy_error)?;
  }

  let mut reserved_multi_names = HashSet::new();
  for category in &categories {
    if child_counts.get(&category.id).copied().unwrap_or_default() == 0 {
      continue;
    }
    let source_id = category.id.to_string();
    let (multi, resumed) = if let Some(target_id) =
      read_mapping(pool, run.id, "category_multi_community", &source_id)
        .await
        .map_err(convert_lemmy_error)?
    {
      (
        MultiCommunity::read(pool, MultiCommunityId(target_id as i32))
          .await
          .map_err(convert_lemmy_error)?,
        true,
      )
    } else {
      let slug = category
        .slug
        .as_deref()
        .filter(|slug| !slug.trim().is_empty())
        .unwrap_or(&category.name);
      let name =
        resolve_multi_community_name(pool, site_id, slug, category.id, &reserved_multi_names)
          .await?;
      let keypair = activitypub_federation::http_signatures::generate_actor_keypair()
        .context("failed to generate a multi-community actor keypair")?;
      let actor_id = MultiCommunity::generate_local_actor_url(&name, &protocol_and_hostname)
        .map_err(convert_lemmy_error)?;
      let inbox_url: DbUrl = Url::parse(&format!("{protocol_and_hostname}/inbox"))?.into();
      let mut form = MultiCommunityInsertForm::new(
        lemmy_db_schema_file::PersonId(creator.person_id),
        InstanceId(target_site.instance_id),
        name.clone(),
        keypair.public_key,
      );
      form.title = Some(truncate_chars(&category.name, 50));
      form.summary = category
        .description
        .as_deref()
        .map(|summary| truncate_chars(summary, 150));
      form.ap_id = Some(actor_id);
      form.local = Some(true);
      form.private_key = Some(keypair.private_key.into());
      form.inbox_url = Some(inbox_url);
      form.origin_local_site_id = Some(site_id);
      let inserted = create_imported_multi_community(pool, run.id, &source_id, site_id, &form)
        .await
        .map_err(convert_lemmy_error)
        .with_context(|| format!("failed to import parent category {}", category.id))?;
      reserved_multi_names.insert(name);
      report.imported_multi_community_count += 1;
      (inserted, false)
    };
    if resumed {
      report.resumed_multi_community_count += 1;
    }
    let descendants = descendant_category_ids(category.id, &categories);
    let descendant_communities = descendants
      .iter()
      .filter_map(|category_id| communities.get(category_id).copied())
      .collect::<Vec<_>>();
    if descendant_communities.len() >= 50 {
      report.unresolved_category_ids.push(category.id);
      continue;
    }
    for community_id in descendant_communities {
      if multi_entry_exists(pool, multi.id, community_id).await? {
        continue;
      }
      MultiCommunityEntry::create(pool, &MultiCommunityEntryForm::new(multi.id, community_id))
        .await
        .map_err(convert_lemmy_error)?;
    }
    update_phase(
      pool,
      run.id,
      "categories_multi_communities",
      Some(&source_id),
      "running",
      report.imported_multi_community_count as i64,
    )
    .await
    .map_err(convert_lemmy_error)?;
  }
  let unresolved = !report.unresolved_category_ids.is_empty();
  report.import_run_status = if unresolved { "failed" } else { "completed" };
  update_phase(
    pool,
    run.id,
    "categories_communities",
    categories
      .last()
      .map(|category| category.id.to_string())
      .as_deref(),
    if unresolved { "failed" } else { "completed" },
    (report.imported_community_count + report.resumed_community_count) as i64,
  )
  .await
  .map_err(convert_lemmy_error)?;
  update_phase(
    pool,
    run.id,
    "categories_multi_communities",
    categories
      .last()
      .map(|category| category.id.to_string())
      .as_deref(),
    if unresolved { "failed" } else { "completed" },
    report.imported_multi_community_count as i64,
  )
  .await
  .map_err(convert_lemmy_error)?;
  let durable_report = serde_json::json!({"categories": report});
  store_run_report(pool, run.id, &durable_report)
    .await
    .map_err(convert_lemmy_error)?;
  set_run_status(pool, run.id, if unresolved { "failed" } else { "running" })
    .await
    .map_err(convert_lemmy_error)?;
  Ok(report)
}

pub async fn import_discussions(
  source_database_url: &str,
  site_id: i32,
  source_fingerprint: &str,
  discourse_version: &str,
  schema_version: i64,
) -> Result<DiscussionImportReport> {
  let mut source = AsyncPgConnection::establish(source_database_url)
    .await
    .context("failed to connect to the restored Discourse source database")?;
  let target_pool = build_db_pool().map_err(convert_lemmy_error)?;
  let pool = &mut DbPool::Pool(&target_pool);
  let site_id = LocalSiteId(site_id);
  let target_site = load_target_site(pool, site_id).await?;
  if target_site.federation_enabled {
    bail!("target site federation must be disabled before importing Discourse discussions");
  }
  let protocol_and_hostname = format!(
    "{}://{}",
    SETTINGS.get_protocol_string(),
    target_site.hostname
  );
  let run = get_or_create_run(
    pool,
    site_id,
    source_fingerprint,
    discourse_version,
    schema_version,
  )
  .await
  .map_err(convert_lemmy_error)?;
  if run.status == "completed" {
    bail!("this archive has already completed for the selected target site");
  }
  if !phase_completed(pool, run.id, "users")
    .await
    .map_err(convert_lemmy_error)?
    || !phase_completed(pool, run.id, "categories_multi_communities")
      .await
      .map_err(convert_lemmy_error)?
  {
    bail!("import accounts and categories before importing discussions");
  }
  set_run_status(pool, run.id, "running")
    .await
    .map_err(convert_lemmy_error)?;

  let mut report = DiscussionImportReport {
    target_site_id: site_id.0,
    source_fingerprint_sha256: source_fingerprint.to_string(),
    importer_revision: 3,
    source_post_count: 0,
    imported_topic_count: 0,
    imported_reply_count: 0,
    resumed_object_count: 0,
    system_author_post_count: 0,
    skipped_deleted_category_post_count: 0,
    reparented_source_post_count: 0,
    unresolved_source_post_ids: Vec::new(),
    historical_polls: Vec::new(),
    import_run_status: "running",
  };
  // Cache stable source mappings for the whole phase. Per-post point queries
  // otherwise turn a large import into thousands of serialized DB round trips.
  let user_mappings = load_import_mapping_cache(pool, run.id, "user").await?;
  let category_mappings = load_import_mapping_cache(pool, run.id, "category_community").await?;
  let mut topic_mappings = load_import_mapping_cache(pool, run.id, "topic").await?;
  let mut post_mappings = load_import_mapping_cache(pool, run.id, "source_discussion_post").await?;
  let topic_target_ids = topic_mappings
    .values()
    .filter_map(|target_id| i32::try_from(*target_id).ok())
    .collect::<Vec<_>>();
  let topic_target_states = if topic_target_ids.is_empty() {
    Vec::new()
  } else {
    diesel::sql_query(
      "SELECT id, creator_id, community_id, origin_local_site_id FROM post \
       WHERE id = ANY($1)",
    )
    .bind::<Array<Integer>, _>(&topic_target_ids)
    .load::<TargetDiscussionPostState>(&mut get_conn(pool).await?)
    .await
    .context("failed to preload imported discussion starter ownership")?
  };
  let mut topic_target_states = topic_target_states
    .into_iter()
    .map(|state| (state.id, state))
    .collect::<HashMap<_, _>>();
  let source_parent_rows = diesel::sql_query(
    "SELECT id, topic_id, post_number, post_type, reply_to_post_number FROM posts",
  )
  .load::<SourceDiscussionParent>(&mut source)
  .await
  .context("failed to preload Discourse reply parent locations")?;
  let source_reply_ids = source_parent_rows
    .iter()
    .filter(|post| post.post_number > 1 && matches!(post.post_type, 1 | 2))
    .map(|post| post.id.to_string())
    .collect::<Vec<_>>();
  let source_parent_ids = source_parent_rows
    .into_iter()
    .map(|post| ((post.topic_id, post.post_number), post))
    .collect::<HashMap<_, _>>();
  let mut comment_paths = HashMap::<i32, Ltree>::new();
  if !source_reply_ids.is_empty() {
    let paths = diesel::sql_query(
      "SELECT m.source_id, c.path::text AS path FROM discourse_import_mapping m \
       JOIN comment c ON c.id = m.target_id \
       WHERE m.run_id = $1 AND m.entity_type = 'source_discussion_post' \
         AND m.source_id = ANY($2)",
    )
    .bind::<BigInt, _>(run.id)
    .bind::<Array<Text>, _>(&source_reply_ids)
    .load::<SourceCommentPath>(&mut get_conn(pool).await?)
    .await
    .context("failed to preload imported reply paths")?;
    for path in paths {
      if let Ok(source_id) = path.source_id.parse::<i32>() {
        comment_paths.insert(source_id, Ltree(path.path));
      }
    }
  }
  let mut last_topic = 0_i32;
  let mut last_number = 0_i32;
  report.skipped_deleted_category_post_count = diesel::sql_query(
    "SELECT COUNT(*) AS count FROM posts p JOIN topics t ON t.id = p.topic_id \
     WHERE t.archetype <> 'private_message' AND (p.post_type IN (1, 2) OR p.post_number = 1) \
       AND t.deleted_at IS NOT NULL AND NOT EXISTS ( \
         SELECT 1 FROM categories c WHERE c.id = t.category_id)",
  )
  .get_result::<CountResult>(&mut source)
  .await
  .context("failed to count posts in deleted Discourse categories")?
  .count as usize;
  loop {
    let batch = diesel::sql_query(
      "SELECT p.id, p.topic_id, p.post_number, p.reply_to_post_number, p.user_id, \
       COALESCE(p.raw, '') AS raw, p.created_at AT TIME ZONE 'UTC' AS created_at, \
       p.updated_at AT TIME ZONE 'UTC' AS updated_at, p.deleted_at IS NOT NULL AS deleted, \
       t.deleted_at IS NOT NULL AS topic_deleted, \
       t.title, t.category_id, t.closed AS topic_closed \
       FROM posts p JOIN topics t ON t.id = p.topic_id \
       WHERE t.archetype <> 'private_message' AND (p.post_type IN (1, 2) OR p.post_number = 1) \
         AND (t.deleted_at IS NULL OR EXISTS (SELECT 1 FROM categories c WHERE c.id = t.category_id)) \
         AND (t.id > $1 OR (t.id = $1 AND p.post_number > $2)) \
       ORDER BY t.id, p.post_number LIMIT 500",
    )
    .bind::<Integer, _>(last_topic)
    .bind::<Integer, _>(last_number)
    .load::<SourceDiscussionPost>(&mut source)
    .await
    .context("failed to read Discourse posts")?;
    if batch.is_empty() {
      break;
    }
    let batch_post_ids = batch.iter().map(|post| post.id).collect::<Vec<_>>();
    let mut batch_polls = read_historical_polls_for_posts(&mut source, &batch_post_ids).await?;
    let mut pending_comments = Vec::new();
    let mut pending_topics = Vec::new();
    let mut existing_root_mappings = Vec::new();
    let mut deleted_topic_target_ids = Vec::new();
    let mut deleted_reply_target_ids = Vec::new();
    for source_post in batch {
      last_topic = source_post.topic_id;
      last_number = source_post.post_number;
      report.source_post_count += 1;
      let historical_polls = batch_polls.remove(&source_post.id).unwrap_or_default();
      let imported_content = append_historical_polls(&source_post.raw, &historical_polls);
      report.historical_polls.extend(historical_polls);
      let source_id = source_post.id.to_string();
      let source_deleted = source_post.deleted || source_post.topic_deleted;
      let mapped_user_id = source_post
        .user_id
        .and_then(|source_user_id| user_mappings.get(&source_user_id.to_string()).copied());
      let target_user_id = match mapped_user_id {
        Some(id) => lemmy_db_schema_file::PersonId(id as i32),
        None => {
          // Discourse system posts, deleted users, and null authors still
          // contain real imported content. Preserve it with explicit system
          // attribution instead of dropping the topic and all its replies.
          report.system_author_post_count += 1;
          lemmy_db_schema_file::PersonId(target_site.system_account)
        }
      };
      let source_category_id = match source_post.category_id {
        Some(id) => id,
        None => {
          report.unresolved_source_post_ids.push(source_post.id);
          continue;
        }
      };
      let target_community_id = category_mappings
        .get(&source_category_id.to_string())
        .copied();
      let target_community_id = match target_community_id {
        Some(id) => CommunityId(id as i32),
        None => {
          report.unresolved_source_post_ids.push(source_post.id);
          continue;
        }
      };

      if source_post.post_number == 1 {
        if let Some(target_id) = topic_mappings
          .get(&source_post.topic_id.to_string())
          .copied()
        {
          let Ok(target_id_i32) = i32::try_from(target_id) else {
            bail!(
              "Discourse topic {} maps to an invalid post ID",
              source_post.topic_id
            );
          };
          let Some(existing_post) = topic_target_states.get(&target_id_i32) else {
            bail!(
              "Discourse topic {} maps to a missing target post",
              source_post.topic_id
            );
          };
          if existing_post.creator_id != target_user_id.0
            || existing_post.community_id != target_community_id.0
            || existing_post.origin_local_site_id != Some(site_id.0)
          {
            bail!(
              "Discourse topic {} maps to a post with conflicting ownership",
              source_post.topic_id
            );
          }
          if source_deleted {
            deleted_topic_target_ids.push(target_id_i32);
          }
          if let Some(existing_mapping) = post_mappings.get(&source_id) {
            if *existing_mapping != target_id {
              bail!(
                "Discourse topic starter {} has a conflicting source mapping",
                source_id
              );
            }
          } else {
            existing_root_mappings.push((source_id.clone(), target_id));
          }
          post_mappings.insert(source_id.clone(), target_id);
          report.resumed_object_count += 1;
          continue;
        }
        let ap_id = imported_object_ap_id(
          &protocol_and_hostname,
          source_fingerprint,
          "topic",
          i64::from(source_post.topic_id),
        )?;
        pending_topics.push(PendingDiscussionTopic {
          source_topic_id: source_post.topic_id,
          source_post_id: source_post.id,
          name: source_post
            .title
            .clone()
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| format!("Untitled topic {}", source_post.topic_id)),
          creator_id: target_user_id.0,
          community_id: target_community_id.0,
          body: imported_content,
          locked: source_post.topic_closed.unwrap_or(false),
          published_at: source_post.created_at,
          updated_at: source_post.updated_at,
          deleted: source_deleted,
          ap_id: ap_id.to_string(),
        });
        continue;
      } else {
        if let Some(target_comment_id) = post_mappings.get(&source_id).copied() {
          if source_deleted {
            deleted_reply_target_ids.push(target_comment_id as i32);
          }
          report.resumed_object_count += 1;
          continue;
        }
        let requested_parent_number = source_post.reply_to_post_number.unwrap_or(1);
        let parent_source_id = resolve_importable_parent_source_id(
          source_post.topic_id,
          source_post.reply_to_post_number,
          &source_parent_ids,
        );
        if requested_parent_number > 1 && parent_source_id.is_none() {
          report.reparented_source_post_count += 1;
        }
        let ap_id = imported_object_ap_id(
          &protocol_and_hostname,
          source_fingerprint,
          "reply",
          i64::from(source_post.id),
        )?;
        pending_comments.push(PendingDiscussionComment {
          source_id: source_post.id,
          topic_id: source_post.topic_id,
          parent_source_id,
          creator_id: target_user_id.0,
          post_id: None,
          community_id: target_community_id.0,
          content: imported_content,
          published_at: source_post.created_at,
          updated_at: source_post.updated_at,
          deleted: source_deleted,
          ap_id: ap_id.to_string(),
        });
      }
    }

    if !pending_topics.is_empty() {
      let pending_topic_states = pending_topics
        .iter()
        .map(|topic| {
          (
            topic.source_topic_id,
            (topic.creator_id, topic.community_id),
          )
        })
        .collect::<HashMap<_, _>>();
      let insert_rows = pending_topics
        .iter()
        .map(|topic| ImportedDiscussionTopic {
          source_topic_id: topic.source_topic_id.to_string(),
          source_post_id: topic.source_post_id.to_string(),
          name: topic.name.clone(),
          creator_id: topic.creator_id,
          community_id: topic.community_id,
          body: topic.body.clone(),
          locked: topic.locked,
          published_at: topic.published_at,
          updated_at: topic.updated_at,
          deleted: topic.deleted,
          ap_id: topic.ap_id.clone(),
        })
        .collect::<Vec<_>>();
      let imported = create_imported_discussion_topics(pool, run.id, site_id, &insert_rows)
        .await
        .map_err(convert_lemmy_error)
        .context("failed to batch import Discourse topics")?;
      for target in imported {
        let source_topic_id = target
          .source_topic_id
          .parse::<i32>()
          .context("batch topic mapping returned an invalid source ID")?;
        let source_post_id = target
          .source_post_id
          .parse::<i32>()
          .context("batch topic mapping returned an invalid starter ID")?;
        let target_id = i64::from(target.target_id);
        topic_mappings.insert(source_topic_id.to_string(), target_id);
        post_mappings.insert(source_post_id.to_string(), target_id);
        if let Some((creator_id, community_id)) = pending_topic_states.get(&source_topic_id) {
          topic_target_states.insert(
            target.target_id,
            TargetDiscussionPostState {
              id: target.target_id,
              creator_id: *creator_id,
              community_id: *community_id,
              origin_local_site_id: Some(site_id.0),
            },
          );
        }
      }
      report.imported_topic_count += pending_topics.len();
    }

    if !existing_root_mappings.is_empty() {
      let (source_ids, target_ids): (Vec<_>, Vec<_>) = existing_root_mappings.into_iter().unzip();
      record_import_mappings(
        pool,
        run.id,
        "source_discussion_post",
        &source_ids,
        &target_ids,
      )
      .await
      .map_err(convert_lemmy_error)?;
    }
    if !deleted_topic_target_ids.is_empty() {
      deleted_topic_target_ids.sort_unstable();
      deleted_topic_target_ids.dedup();
      diesel::sql_query(
        "UPDATE post SET deleted = TRUE WHERE id = ANY($1) AND origin_local_site_id = $2",
      )
      .bind::<Array<Integer>, _>(&deleted_topic_target_ids)
      .bind::<Integer, _>(site_id.0)
      .execute(&mut get_conn(pool).await?)
      .await
      .context("failed to preserve deleted Discourse topic state")?;
    }
    if !deleted_reply_target_ids.is_empty() {
      deleted_reply_target_ids.sort_unstable();
      deleted_reply_target_ids.dedup();
      diesel::sql_query(
        "UPDATE comment SET deleted = TRUE WHERE id = ANY($1) AND origin_local_site_id = $2",
      )
      .bind::<Array<Integer>, _>(&deleted_reply_target_ids)
      .bind::<Integer, _>(site_id.0)
      .execute(&mut get_conn(pool).await?)
      .await
      .context("failed to preserve deleted Discourse reply state")?;
    }

    let mut comments_with_target_post = Vec::with_capacity(pending_comments.len());
    for mut pending in pending_comments {
      let Some(target_id) = topic_mappings.get(&pending.topic_id.to_string()).copied() else {
        report.unresolved_source_post_ids.push(pending.source_id);
        continue;
      };
      let Ok(target_post_id) = i32::try_from(target_id) else {
        report.unresolved_source_post_ids.push(pending.source_id);
        continue;
      };
      pending.post_id = Some(target_post_id);
      comments_with_target_post.push(pending);
    }
    let mut pending_comments = comments_with_target_post;

    while !pending_comments.is_empty() {
      let mut ready = Vec::new();
      let mut waiting = Vec::new();
      for pending in pending_comments {
        let parent_path = match pending.parent_source_id {
          Some(parent_id)
            if post_mappings.contains_key(&parent_id.to_string())
              && comment_paths.contains_key(&parent_id) =>
          {
            comment_paths.get(&parent_id).map(|path| path.0.clone())
          }
          Some(_) => {
            waiting.push(pending);
            continue;
          }
          None => None,
        };
        ready.push((pending, parent_path));
      }
      if ready.is_empty() {
        report
          .unresolved_source_post_ids
          .extend(waiting.into_iter().map(|pending| pending.source_id));
        break;
      }
      let insert_rows = ready
        .iter()
        .map(|(pending, parent_path)| ImportedDiscussionComment {
          source_id: pending.source_id.to_string(),
          creator_id: pending.creator_id,
          post_id: pending
            .post_id
            .expect("target post is resolved before reply insertion"),
          community_id: pending.community_id,
          content: pending.content.clone(),
          published_at: pending.published_at,
          updated_at: pending.updated_at,
          deleted: pending.deleted,
          ap_id: pending.ap_id.clone(),
          parent_path: parent_path.clone(),
        })
        .collect::<Vec<_>>();
      let imported = create_imported_discussion_comments(pool, run.id, site_id, &insert_rows)
        .await
        .map_err(convert_lemmy_error)
        .context("failed to batch import Discourse replies")?;
      for target in imported {
        let source_id = target
          .source_id
          .parse::<i32>()
          .context("batch reply mapping returned an invalid source ID")?;
        post_mappings.insert(target.source_id, i64::from(target.target_id));
        comment_paths.insert(source_id, Ltree(target.path));
      }
      report.imported_reply_count += ready.len();
      pending_comments = waiting;
    }
    update_phase(
      pool,
      run.id,
      "discussions",
      Some(&format!("{}:{}", last_topic, last_number)),
      "running",
      (report.imported_topic_count + report.imported_reply_count + report.resumed_object_count)
        as i64,
    )
    .await
    .map_err(convert_lemmy_error)?;
  }
  report.unresolved_source_post_ids.sort_unstable();
  report.unresolved_source_post_ids.dedup();
  let has_unresolved_posts = !report.unresolved_source_post_ids.is_empty();
  report.import_run_status = if has_unresolved_posts
    || report.skipped_deleted_category_post_count > 0
    || report.reparented_source_post_count > 0
  {
    "completed_with_skips"
  } else {
    "completed"
  };
  update_phase(
    pool,
    run.id,
    "discussions",
    Some(&format!("{}:{}", last_topic, last_number)),
    "completed",
    (report.imported_topic_count + report.imported_reply_count + report.resumed_object_count)
      as i64,
  )
  .await
  .map_err(convert_lemmy_error)?;
  let durable_report = serde_json::json!({"discussions": report});
  store_run_report(pool, run.id, &durable_report)
    .await
    .map_err(convert_lemmy_error)?;
  set_run_status(pool, run.id, "running")
    .await
    .map_err(convert_lemmy_error)?;
  Ok(report)
}

pub async fn import_private_messages(
  source_database_url: &str,
  site_id: i32,
  source_fingerprint: &str,
  discourse_version: &str,
  schema_version: i64,
) -> Result<PrivateMessageImportReport> {
  let mut source = AsyncPgConnection::establish(source_database_url)
    .await
    .context("failed to connect to the restored Discourse source database")?;
  let target_pool = build_db_pool().map_err(convert_lemmy_error)?;
  let pool = &mut DbPool::Pool(&target_pool);
  let site_id = LocalSiteId(site_id);
  let target_site = load_target_site(pool, site_id).await?;
  if target_site.federation_enabled {
    bail!("target site federation must be disabled before importing Discourse private messages");
  }
  let protocol_and_hostname = format!(
    "{}://{}",
    SETTINGS.get_protocol_string(),
    target_site.hostname
  );
  let run = get_or_create_run(
    pool,
    site_id,
    source_fingerprint,
    discourse_version,
    schema_version,
  )
  .await
  .map_err(convert_lemmy_error)?;
  if run.status == "completed" {
    bail!("this archive has already completed for the selected target site");
  }
  if !phase_completed(pool, run.id, "users")
    .await
    .map_err(convert_lemmy_error)?
  {
    bail!("import accounts before importing private messages");
  }
  set_run_status(pool, run.id, "running")
    .await
    .map_err(convert_lemmy_error)?;

  let mut report = PrivateMessageImportReport {
    target_site_id: site_id.0,
    source_fingerprint_sha256: source_fingerprint.to_string(),
    source_pm_post_count: 0,
    source_chat_message_count: 0,
    imported_pm_message_count: 0,
    resumed_pm_message_count: 0,
    unresolved_source_pm_post_ids: Vec::new(),
    pairwise_group_topic_ids: Vec::new(),
    pairwise_group_chat_channel_ids: Vec::new(),
    unresolved_chat_message_ids: Vec::new(),
    source_chat_messages_with_attachments: 0,
    source_chat_messages_with_structured_blocks: 0,
    system_sender_message_count: 0,
    unmapped_source_participant_count: 0,
    warnings: Vec::new(),
    import_run_status: "running",
  };
  let user_mappings = load_import_mapping_cache(pool, run.id, "user").await?;
  let mut private_message_mappings =
    load_import_mapping_cache(pool, run.id, "private_message").await?;
  let mut participant_cache: HashMap<i32, Vec<i32>> = HashMap::new();
  let mut last_source_post_id = 0_i32;
  loop {
    let batch = diesel::sql_query(
      "SELECT p.id, p.topic_id, p.user_id, COALESCE(p.raw, '') AS raw, \
       p.created_at AT TIME ZONE 'UTC' AS created_at, \
       p.updated_at AT TIME ZONE 'UTC' AS updated_at, p.deleted_at IS NOT NULL AS deleted \
       FROM posts p JOIN topics t ON t.id = p.topic_id \
       WHERE t.archetype = 'private_message' AND p.post_type = 1 AND p.id > $1 \
       ORDER BY p.id LIMIT 500",
    )
    .bind::<Integer, _>(last_source_post_id)
    .load::<SourcePrivateMessagePost>(&mut source)
    .await
    .context("failed to read Discourse private-message posts")?;
    if batch.is_empty() {
      break;
    }
    for source_post in batch {
      last_source_post_id = source_post.id;
      report.source_pm_post_count += 1;
      let participants = if let Some(participants) = participant_cache.get(&source_post.topic_id) {
        participants.clone()
      } else {
        let participants = diesel::sql_query(
          "SELECT user_id FROM topic_allowed_users WHERE topic_id = $1 \
           UNION SELECT gu.user_id FROM topic_allowed_groups tag \
             JOIN group_users gu ON gu.group_id = tag.group_id WHERE tag.topic_id = $1 \
           UNION SELECT user_id FROM posts WHERE topic_id = $1 AND user_id IS NOT NULL \
           ORDER BY user_id",
        )
        .bind::<Integer, _>(source_post.topic_id)
        .load::<SourceParticipant>(&mut source)
        .await
        .context("failed to read Discourse private-message participants")?
        .into_iter()
        .map(|participant| participant.user_id)
        .collect::<Vec<_>>();
        participant_cache.insert(source_post.topic_id, participants.clone());
        participants
      };
      let recipients = private_message_recipient_source_ids(source_post.user_id, &participants);
      if participants.len() > 2
        && !report
          .pairwise_group_topic_ids
          .contains(&source_post.topic_id)
      {
        report.pairwise_group_topic_ids.push(source_post.topic_id);
      }
      let sender_id = imported_pm_person_id(
        &user_mappings,
        source_post.user_id,
        target_site.system_account,
      );
      let sender_id = sender_id.unwrap_or_else(|| {
        report.unmapped_source_participant_count += 1;
        i64::from(target_site.system_account)
      });
      if source_post
        .user_id
        .is_none_or(|id| id <= 0 || !user_mappings.contains_key(&id.to_string()))
      {
        report.system_sender_message_count += 1;
      }
      let sender_id = lemmy_db_schema_file::PersonId(sender_id as i32);

      let mut mapped_recipients = Vec::new();
      for source_recipient_id in recipients {
        if let Some(recipient_id) = imported_pm_person_id(
          &user_mappings,
          Some(source_recipient_id),
          target_site.system_account,
        ) {
          mapped_recipients.push((source_recipient_id, recipient_id));
        } else {
          report.unmapped_source_participant_count += 1;
        }
      }
      if mapped_recipients.is_empty() {
        let fallback_source_id = source_post
          .user_id
          .filter(|id| user_mappings.contains_key(&id.to_string()))
          .unwrap_or(-1);
        let fallback_target_id = imported_pm_person_id(
          &user_mappings,
          Some(fallback_source_id),
          target_site.system_account,
        )
        .unwrap_or(i64::from(target_site.system_account));
        mapped_recipients.push((fallback_source_id, fallback_target_id));
      }
      let mut imported_recipient_ids = HashSet::new();
      for (source_recipient_id, recipient_id) in mapped_recipients {
        if !imported_recipient_ids.insert(recipient_id) {
          continue;
        }
        let target_recipient_id = lemmy_db_schema_file::PersonId(recipient_id as i32);
        let mapping_key = format!(
          "{}:{}:{}",
          source_post.topic_id, source_post.id, source_recipient_id
        );
        if private_message_mappings.contains_key(&mapping_key) {
          report.resumed_pm_message_count += 1;
          continue;
        }
        let ap_id = imported_object_ap_id(
          &protocol_and_hostname,
          source_fingerprint,
          &format!("private-message/{source_recipient_id}"),
          i64::from(source_post.id),
        )?;
        let mut form =
          PrivateMessageInsertForm::new(sender_id, target_recipient_id, source_post.raw.clone());
        form.deleted = Some(source_post.deleted);
        form.published_at = Some(source_post.created_at);
        form.updated_at = source_post.updated_at;
        form.ap_id = Some(ap_id);
        form.local = Some(true);
        form.origin_local_site_id = Some(site_id);
        let imported_message = create_imported_private_message(
          pool,
          run.id,
          &mapping_key,
          &source_post.id.to_string(),
          site_id,
          true,
          &form,
        )
        .await
        .map_err(convert_lemmy_error)
        .with_context(|| {
          format!(
            "failed to import Discourse private message {}",
            source_post.id
          )
        })?;
        private_message_mappings.insert(mapping_key, i64::from(imported_message.id.0));
        report.imported_pm_message_count += 1;
      }
      if report.source_pm_post_count % 100 == 0 {
        update_phase(
          pool,
          run.id,
          "private_messages",
          Some(&source_post.id.to_string()),
          "running",
          (report.imported_pm_message_count + report.resumed_pm_message_count) as i64,
        )
        .await
        .map_err(convert_lemmy_error)?;
      }
    }
  }
  let chat_tables = diesel::sql_query(
    "SELECT to_regclass('public.chat_messages') IS NOT NULL AS has_messages, \
     to_regclass('public.chat_channels') IS NOT NULL AS has_channels, \
     to_regclass('public.direct_message_channels') IS NOT NULL AS has_dm_channels, \
     to_regclass('public.direct_message_users') IS NOT NULL AS has_dm_users",
  )
  .get_result::<SourceChatTables>(&mut source)
  .await
  .context("failed to inspect optional Discourse Chat tables")?;
  let all_chat_tables_present = chat_tables.has_messages
    && chat_tables.has_channels
    && chat_tables.has_dm_channels
    && chat_tables.has_dm_users;
  let any_chat_table_present = chat_tables.has_messages
    || chat_tables.has_channels
    || chat_tables.has_dm_channels
    || chat_tables.has_dm_users;
  let incomplete_chat_tables = any_chat_table_present && !all_chat_tables_present;
  if all_chat_tables_present {
    let mut last_chat_message_id = 0_i64;
    let mut chat_participant_cache = HashMap::<i64, Vec<i32>>::new();
    loop {
      let batch = diesel::sql_query(
        "SELECT m.id, dmc.id AS direct_message_channel_id, \
         dmc.\"group\" AS is_group, m.user_id, COALESCE(m.message, m.cooked, '') AS raw, \
         m.created_at AT TIME ZONE 'UTC' AS created_at, \
         m.updated_at AT TIME ZONE 'UTC' AS updated_at, \
         m.deleted_at IS NOT NULL AS deleted, \
         EXISTS (SELECT 1 FROM upload_references ur WHERE ur.target_id = m.id \
           AND ur.target_type = 'ChatMessage') AS has_attachments, \
         m.blocks IS NOT NULL AND m.blocks <> 'null'::jsonb AS has_structured_blocks \
         FROM chat_messages m \
         JOIN chat_channels cc ON cc.id = m.chat_channel_id AND cc.chatable_type = 'DirectMessage' \
         JOIN direct_message_channels dmc ON dmc.id = cc.chatable_id \
         WHERE m.id > $1 ORDER BY m.id LIMIT 500",
      )
      .bind::<BigInt, _>(last_chat_message_id)
      .load::<SourceChatDirectMessage>(&mut source)
      .await
      .context("failed to read Discourse direct-message chat messages")?;
      if batch.is_empty() {
        break;
      }
      for chat_message in batch {
        last_chat_message_id = chat_message.id;
        report.source_chat_message_count += 1;
        report.source_chat_messages_with_attachments += usize::from(chat_message.has_attachments);
        report.source_chat_messages_with_structured_blocks +=
          usize::from(chat_message.has_structured_blocks);
        let participants = if let Some(participants) =
          chat_participant_cache.get(&chat_message.direct_message_channel_id)
        {
          participants.clone()
        } else {
          let participants = diesel::sql_query(
            "SELECT user_id FROM direct_message_users \
             WHERE direct_message_channel_id = $1 ORDER BY user_id",
          )
          .bind::<BigInt, _>(chat_message.direct_message_channel_id)
          .load::<SourceParticipant>(&mut source)
          .await
          .context("failed to read Discourse direct-message channel participants")?
          .into_iter()
          .map(|participant| participant.user_id)
          .collect::<Vec<_>>();
          chat_participant_cache
            .insert(chat_message.direct_message_channel_id, participants.clone());
          participants
        };
        let mut recipients = participants
          .iter()
          .copied()
          .filter(|user_id| Some(*user_id) != chat_message.user_id)
          .collect::<Vec<_>>();
        if recipients.is_empty() {
          recipients = if chat_message.user_id.is_none() && !participants.is_empty() {
            participants.clone()
          } else {
            vec![chat_message.user_id.unwrap_or(-1)]
          };
        }
        if (chat_message.is_group || recipients.len() > 1)
          && !report
            .pairwise_group_chat_channel_ids
            .contains(&chat_message.direct_message_channel_id)
        {
          report
            .pairwise_group_chat_channel_ids
            .push(chat_message.direct_message_channel_id);
        }
        if recipients.is_empty() {
          report.unresolved_chat_message_ids.push(chat_message.id);
          continue;
        }
        let sender_id = imported_pm_person_id(
          &user_mappings,
          chat_message.user_id,
          target_site.system_account,
        )
        .unwrap_or_else(|| {
          report.unmapped_source_participant_count += 1;
          i64::from(target_site.system_account)
        });
        if chat_message
          .user_id
          .is_none_or(|id| id <= 0 || !user_mappings.contains_key(&id.to_string()))
        {
          report.system_sender_message_count += 1;
        }
        let mut mapped_recipients = Vec::new();
        for source_recipient_id in recipients {
          if let Some(recipient_id) = imported_pm_person_id(
            &user_mappings,
            Some(source_recipient_id),
            target_site.system_account,
          ) {
            mapped_recipients.push((source_recipient_id, recipient_id));
          } else {
            report.unmapped_source_participant_count += 1;
          }
        }
        if mapped_recipients.is_empty() {
          let fallback_source_id = chat_message
            .user_id
            .filter(|id| user_mappings.contains_key(&id.to_string()))
            .unwrap_or(-1);
          let fallback_target_id = imported_pm_person_id(
            &user_mappings,
            Some(fallback_source_id),
            target_site.system_account,
          )
          .unwrap_or(i64::from(target_site.system_account));
          mapped_recipients.push((fallback_source_id, fallback_target_id));
        }
        let mut imported_recipient_ids = HashSet::new();
        for (source_recipient_id, recipient_id) in mapped_recipients {
          if !imported_recipient_ids.insert(recipient_id) {
            continue;
          }
          // A leading zero distinguishes Chat messages from legacy PM post IDs;
          // both still fit the validation ledger's sender lookup convention.
          let source_message_key = format!("0:{}", chat_message.id);
          let mapping_key = format!(
            "{}:{}:{}",
            source_message_key, chat_message.direct_message_channel_id, source_recipient_id
          );
          if private_message_mappings.contains_key(&mapping_key) {
            report.resumed_pm_message_count += 1;
            continue;
          }
          let ap_id = imported_object_ap_id(
            &protocol_and_hostname,
            source_fingerprint,
            &format!(
              "chat-private-message/{}/{source_recipient_id}",
              chat_message.direct_message_channel_id
            ),
            chat_message.id,
          )?;
          let mut form = PrivateMessageInsertForm::new(
            lemmy_db_schema_file::PersonId(sender_id as i32),
            lemmy_db_schema_file::PersonId(recipient_id as i32),
            chat_message.raw.clone(),
          );
          form.deleted = Some(chat_message.deleted);
          form.published_at = Some(chat_message.created_at);
          form.updated_at = chat_message.updated_at;
          form.ap_id = Some(ap_id);
          form.local = Some(true);
          form.origin_local_site_id = Some(site_id);
          let imported_message = create_imported_private_message(
            pool,
            run.id,
            &mapping_key,
            &source_message_key,
            site_id,
            true,
            &form,
          )
          .await
          .map_err(convert_lemmy_error)
          .with_context(|| {
            format!(
              "failed to import Discourse Chat message {}",
              chat_message.id
            )
          })?;
          private_message_mappings.insert(mapping_key, i64::from(imported_message.id.0));
          report.imported_pm_message_count += 1;
        }
        if report.source_chat_message_count % 100 == 0 {
          update_phase(
            pool,
            run.id,
            "private_messages",
            Some(&last_chat_message_id.to_string()),
            "running",
            (report.imported_pm_message_count + report.resumed_pm_message_count) as i64,
          )
          .await
          .map_err(convert_lemmy_error)?;
        }
      }
    }
  } else if incomplete_chat_tables {
    report.warnings.push(
      "Discourse Chat tables are incomplete; direct-message chat history was not imported and the phase cannot complete"
        .to_string(),
    );
  } else {
    report.warnings.push(
      "Discourse Chat tables are absent; direct-message chat history was not imported".to_string(),
    );
  }
  if report.source_chat_messages_with_attachments > 0 {
    report.warnings.push(format!(
      "{} source direct-message Chat messages contain attachments; media URLs are rewritten in the media phase",
      report.source_chat_messages_with_attachments
    ));
  }
  if report.system_sender_message_count > 0 {
    report.warnings.push(format!(
      "{} messages with an unknown, unmapped, or Discourse system/notification-bot author were imported with the target site's system account as sender; recipients remain limited to recorded message participants",
      report.system_sender_message_count
    ));
  }
  if report.unmapped_source_participant_count > 0 {
    report.warnings.push(format!(
      "{} source participant endpoints had no imported user account and were skipped; messages were still copied for mapped participants, or kept system-only when no mapped participant remained",
      report.unmapped_source_participant_count
    ));
  }
  if report.source_chat_messages_with_structured_blocks > 0 {
    report.warnings.push(format!(
      "{} source direct-message Chat messages contain structured blocks; only the text field is preserved when the message is imported",
      report.source_chat_messages_with_structured_blocks
    ));
  }
  if report.source_chat_message_count > 0 {
    report.warnings.push(
      "Chat direct-message recipients come from the current channel membership snapshot; historical members who have left cannot be reconstructed"
        .to_string(),
    );
  }
  report.pairwise_group_topic_ids.sort_unstable();
  report.pairwise_group_topic_ids.dedup();
  report.pairwise_group_chat_channel_ids.sort_unstable();
  report.pairwise_group_chat_channel_ids.dedup();
  report.unresolved_chat_message_ids.sort_unstable();
  report.unresolved_chat_message_ids.dedup();
  let unresolved = !report.unresolved_source_pm_post_ids.is_empty()
    || !report.unresolved_chat_message_ids.is_empty()
    || incomplete_chat_tables;
  report.import_run_status = if unresolved { "failed" } else { "completed" };
  update_phase(
    pool,
    run.id,
    "private_messages",
    Some(&last_source_post_id.to_string()),
    if unresolved { "failed" } else { "completed" },
    (report.imported_pm_message_count + report.resumed_pm_message_count) as i64,
  )
  .await
  .map_err(convert_lemmy_error)?;
  let durable_report = serde_json::json!({"private_messages": report});
  store_run_report(pool, run.id, &durable_report)
    .await
    .map_err(convert_lemmy_error)?;
  set_run_status(pool, run.id, if unresolved { "failed" } else { "running" })
    .await
    .map_err(convert_lemmy_error)?;
  Ok(report)
}

pub async fn export_legacy_urls(
  source_database_url: &str,
  site_id: i32,
  source_fingerprint: &str,
  discourse_version: &str,
  schema_version: i64,
) -> Result<(Vec<(String, String)>, LegacyUrlExportReport)> {
  let mut source = AsyncPgConnection::establish(source_database_url)
    .await
    .context("failed to connect to the restored Discourse source database")?;
  let target_pool = build_db_pool().map_err(convert_lemmy_error)?;
  let pool = &mut DbPool::Pool(&target_pool);
  let site_id = LocalSiteId(site_id);
  let _target_site = load_target_site(pool, site_id).await?;
  let run = get_or_create_run(
    pool,
    site_id,
    source_fingerprint,
    discourse_version,
    schema_version,
  )
  .await
  .map_err(convert_lemmy_error)?;
  if !phase_completed(pool, run.id, "discussions")
    .await
    .map_err(convert_lemmy_error)?
  {
    bail!("complete the public discussion phase before exporting legacy URLs");
  }

  let target_conn = &mut get_conn(pool).await?;
  let topic_mappings = diesel::sql_query(
    "SELECT source_id, target_id FROM discourse_import_mapping \
     WHERE run_id = $1 AND entity_type = 'topic'",
  )
  .bind::<BigInt, _>(run.id)
  .load::<TargetSourceMapping>(target_conn)
  .await
  .context("failed to read imported topic mappings")?;
  let topic_targets = topic_mappings
    .into_iter()
    .filter_map(|mapping| {
      mapping
        .source_id
        .parse::<i32>()
        .ok()
        .map(|source_id| (source_id, mapping.target_id))
    })
    .collect::<HashMap<_, _>>();
  let reply_mappings = diesel::sql_query(
    "SELECT source_id, target_id FROM discourse_import_mapping \
     WHERE run_id = $1 AND entity_type = 'source_discussion_post'",
  )
  .bind::<BigInt, _>(run.id)
  .load::<TargetSourceMapping>(target_conn)
  .await
  .context("failed to read imported reply mappings")?;
  let reply_targets = reply_mappings
    .into_iter()
    .filter_map(|mapping| {
      mapping
        .source_id
        .parse::<i32>()
        .ok()
        .map(|source_id| (source_id, mapping.target_id))
    })
    .collect::<HashMap<_, _>>();

  let source_posts = diesel::sql_query(
    "SELECT t.id AS topic_id, p.id AS source_post_id, p.post_number \
     FROM topics t JOIN posts p ON p.topic_id = t.id \
     WHERE t.archetype <> 'private_message' AND (p.post_type IN (1, 2) OR p.post_number = 1) \
       AND (t.deleted_at IS NULL OR EXISTS (SELECT 1 FROM categories c WHERE c.id = t.category_id)) \
     ORDER BY t.id, p.post_number",
  )
  .load::<SourceLegacyPost>(&mut source)
  .await
  .context("failed to read Discourse URLs for imported discussions")?;
  let mut entries = std::collections::BTreeMap::new();
  let mut report = LegacyUrlExportReport {
    target_site_id: site_id.0,
    source_fingerprint_sha256: source_fingerprint.to_string(),
    generated_entry_count: 0,
    unmapped_source_post_ids: Vec::new(),
    import_run_status: "running",
  };
  for source_post in source_posts {
    let Some(target_post_id) = topic_targets.get(&source_post.topic_id).copied() else {
      report
        .unmapped_source_post_ids
        .push(source_post.source_post_id);
      continue;
    };
    let target_path = if source_post.post_number <= 1 {
      format!("/post/{target_post_id}")
    } else if let Some(target_comment_id) = reply_targets.get(&source_post.source_post_id) {
      format!("/post/{target_post_id}/{target_comment_id}")
    } else {
      report
        .unmapped_source_post_ids
        .push(source_post.source_post_id);
      continue;
    };
    entries.insert(
      format!(
        "{}:{}",
        source_post.topic_id,
        source_post.post_number.max(1)
      ),
      target_path.clone(),
    );
    entries.insert(format!("{}:last", source_post.topic_id), target_path);
  }
  report.unmapped_source_post_ids.sort_unstable();
  report.unmapped_source_post_ids.dedup();
  report.generated_entry_count = entries.len();
  let entries = entries.into_iter().collect();
  Ok((entries, report))
}

pub async fn import_interactions(
  source_database_url: &str,
  site_id: i32,
  source_fingerprint: &str,
  discourse_version: &str,
  schema_version: i64,
) -> Result<InteractionImportReport> {
  let mut source = AsyncPgConnection::establish(source_database_url)
    .await
    .context("failed to connect to the restored Discourse source database")?;
  let target_pool = build_db_pool().map_err(convert_lemmy_error)?;
  let pool = &mut DbPool::Pool(&target_pool);
  let site_id = LocalSiteId(site_id);
  let target_site = load_target_site(pool, site_id).await?;
  if target_site.federation_enabled {
    bail!("target site federation must be disabled before importing interactions");
  }
  let run = get_or_create_run(
    pool,
    site_id,
    source_fingerprint,
    discourse_version,
    schema_version,
  )
  .await
  .map_err(convert_lemmy_error)?;
  if !phase_completed(pool, run.id, "users")
    .await
    .map_err(convert_lemmy_error)?
    || !phase_completed(pool, run.id, "discussions")
      .await
      .map_err(convert_lemmy_error)?
  {
    bail!("import users and public discussions before importing interactions");
  }
  set_run_status(pool, run.id, "running")
    .await
    .map_err(convert_lemmy_error)?;
  let user_mappings = load_import_mapping_cache(pool, run.id, "user").await?;
  let topic_mappings = load_import_mapping_cache(pool, run.id, "topic").await?;
  let post_mappings = load_import_mapping_cache(pool, run.id, "source_discussion_post").await?;
  let mut like_mappings = load_import_mapping_cache(pool, run.id, "like").await?;
  let mut bookmark_mappings = load_import_mapping_cache(pool, run.id, "bookmark").await?;
  let _ = rustls::crypto::ring::default_provider().install_default();
  let mut report = InteractionImportReport {
    target_site_id: site_id.0,
    source_fingerprint_sha256: source_fingerprint.to_string(),
    importer_revision: 3,
    source_active_like_count: 0,
    skipped_deleted_category_like_count: 0,
    imported_vote_count: 0,
    resumed_vote_count: 0,
    source_bookmark_count: 0,
    imported_bookmark_count: 0,
    resumed_bookmark_count: 0,
    unsupported_bookmark_count: 0,
    unsupported_action_count: 0,
    skipped_deleted_category_bookmark_count: 0,
    skipped_unmapped_actor_like_ids: Vec::new(),
    skipped_unmapped_actor_bookmark_ids: Vec::new(),
    unresolved_like_action_ids: Vec::new(),
    unresolved_bookmark_ids: Vec::new(),
    unresolved_interaction_ids: Vec::new(),
    import_run_status: "running",
  };
  report.skipped_deleted_category_like_count = diesel::sql_query(
    "SELECT COUNT(*) AS count FROM post_actions pa JOIN posts p ON p.id = pa.post_id \
     JOIN topics t ON t.id = p.topic_id WHERE pa.deleted_at IS NULL \
       AND pa.post_action_type_id = 2 AND t.archetype <> 'private_message' \
       AND (p.post_type IN (1, 2) OR p.post_number = 1) AND t.deleted_at IS NOT NULL \
       AND NOT EXISTS (SELECT 1 FROM categories c WHERE c.id = t.category_id)",
  )
  .get_result::<CountResult>(&mut source)
  .await
  .context("failed to count likes on deleted topics with missing categories")?
  .count as usize;
  let mut action_cursor = 0_i32;
  loop {
    let actions = diesel::sql_query(
      "SELECT pa.id, p.id AS source_post_id, p.topic_id, p.post_number, pa.user_id, \
       pa.created_at AT TIME ZONE 'UTC' AS created_at \
       FROM post_actions pa JOIN posts p ON p.id = pa.post_id \
       JOIN topics t ON t.id = p.topic_id \
       WHERE pa.id > $1 AND pa.post_action_type_id = 2 AND pa.deleted_at IS NULL \
         AND t.archetype <> 'private_message' \
         AND (p.post_type IN (1, 2) OR p.post_number = 1) \
         AND (t.deleted_at IS NULL OR EXISTS (SELECT 1 FROM categories c WHERE c.id = t.category_id)) \
       ORDER BY pa.id LIMIT 500",
    )
    .bind::<Integer, _>(action_cursor)
    .load::<SourceLike>(&mut source)
    .await
    .context("failed to read Discourse like actions")?;
    if actions.is_empty() {
      break;
    }
    for action in actions {
      action_cursor = action.id;
      report.source_active_like_count += 1;
      let source_action_id = action.id.to_string();
      if like_mappings.contains_key(&source_action_id) {
        report.resumed_vote_count += 1;
      } else {
        let object_id = if action.post_number == 1 {
          topic_mappings.get(&action.topic_id.to_string()).copied()
        } else {
          post_mappings
            .get(&action.source_post_id.to_string())
            .copied()
        };
        let Some(object_id) = object_id else {
          report.unresolved_like_action_ids.push(i64::from(action.id));
          report.unresolved_interaction_ids.push(i64::from(action.id));
          continue;
        };
        let person_id = user_mappings.get(&action.user_id.to_string()).copied();
        let Some(person_id) = person_id else {
          report
            .skipped_unmapped_actor_like_ids
            .push(i64::from(action.id));
          continue;
        };
        let inserted = create_imported_vote(
          pool,
          run.id,
          &source_action_id,
          lemmy_db_schema_file::PersonId(person_id as i32),
          object_id as i32,
          action.post_number == 1,
          action.created_at,
        )
        .await
        .map_err(convert_lemmy_error)
        .with_context(|| format!("failed to import Discourse like {}", action.id))?;
        if inserted {
          report.imported_vote_count += 1;
          like_mappings.insert(source_action_id, i64::from(object_id));
        } else {
          report.resumed_vote_count += 1;
        }
      }
      if report.source_active_like_count % 10_000 == 0 {
        eprintln!(
          "[import-interactions] Processed {} likes ({} imported, {} resumed, {} unresolved)",
          report.source_active_like_count,
          report.imported_vote_count,
          report.resumed_vote_count,
          report.unresolved_like_action_ids.len(),
        );
      }
    }
    update_phase(
      pool,
      run.id,
      "interactions",
      Some(&format!("likes:{action_cursor};bookmarks:0")),
      "running",
      (report.imported_vote_count + report.resumed_vote_count) as i64,
    )
    .await
    .map_err(convert_lemmy_error)?;
  }

  let unsupported_action_count = diesel::sql_query(
    "SELECT \
       (SELECT COUNT(*) FROM post_actions WHERE deleted_at IS NULL AND post_action_type_id <> 2) + \
       (SELECT COUNT(*) FROM post_actions pa JOIN posts p ON p.id = pa.post_id \
        JOIN topics t ON t.id = p.topic_id WHERE pa.deleted_at IS NULL \
        AND pa.post_action_type_id = 2 \
        AND (t.archetype = 'private_message' OR (p.post_type NOT IN (1, 2) AND p.post_number <> 1))) AS count",
  )
  .get_result::<CountResult>(&mut source)
  .await
  .context("failed to count unsupported Discourse post actions")?;
  report.unsupported_action_count = unsupported_action_count.count as usize;

  let mut bookmark_cursor = 0_i64;
  loop {
    let bookmarks = diesel::sql_query(
      "SELECT id, user_id, bookmarkable_id, bookmarkable_type, \
       created_at AT TIME ZONE 'UTC' AS created_at \
       FROM bookmarks WHERE id > $1 ORDER BY id LIMIT 500",
    )
    .bind::<BigInt, _>(bookmark_cursor)
    .load::<SourceBookmark>(&mut source)
    .await
    .context("failed to read Discourse bookmarks")?;
    if bookmarks.is_empty() {
      break;
    }
    for bookmark in bookmarks {
      bookmark_cursor = bookmark.id;
      report.source_bookmark_count += 1;
      let source_bookmark_id = bookmark.id.to_string();
      if bookmark_mappings.contains_key(&source_bookmark_id) {
        report.resumed_bookmark_count += 1;
        continue;
      }
      let (target_object, is_post) = match (
        bookmark.bookmarkable_type.as_deref(),
        bookmark.bookmarkable_id,
      ) {
        (Some("Topic"), Some(source_topic_id)) => {
          let topic = diesel::sql_query(
            "SELECT t.archetype, t.deleted_at IS NOT NULL AS deleted, \
             EXISTS (SELECT 1 FROM categories c WHERE c.id = t.category_id) AS category_exists \
             FROM topics t WHERE t.id = $1",
          )
          .bind::<BigInt, _>(source_topic_id)
          .get_result::<SourceTopicArchetype>(&mut source)
          .await
          .optional()
          .context("failed to resolve bookmarked Discourse topic")?;
          let Some(topic) = topic.filter(|topic| topic.archetype != "private_message") else {
            report.unsupported_bookmark_count += 1;
            continue;
          };
          if topic.deleted && !topic.category_exists {
            report.skipped_deleted_category_bookmark_count += 1;
            continue;
          }
          (
            topic_mappings.get(&source_topic_id.to_string()).copied(),
            true,
          )
        }
        (Some("Post"), Some(source_post_id)) => {
          let source_post = diesel::sql_query(
            "SELECT p.topic_id, p.post_number, \
             EXISTS (SELECT 1 FROM categories c WHERE c.id = t.category_id) AS category_exists, \
             (t.deleted_at IS NOT NULL) AS topic_deleted \
             FROM posts p JOIN topics t ON t.id = p.topic_id \
             WHERE p.id = $1 AND t.archetype <> 'private_message' \
               AND (p.post_type IN (1, 2) OR p.post_number = 1) \
               AND (t.deleted_at IS NULL OR EXISTS (SELECT 1 FROM categories c WHERE c.id = t.category_id))",
          )
          .bind::<BigInt, _>(source_post_id)
          .get_result::<SourcePostLocation>(&mut source)
          .await
          .optional()
          .context("failed to resolve bookmarked Discourse post")?;
          let Some(source_post) = source_post else {
            report.unsupported_bookmark_count += 1;
            continue;
          };
          if source_post.topic_deleted && !source_post.category_exists {
            report.skipped_deleted_category_bookmark_count += 1;
            continue;
          }
          let entity_type = if source_post.post_number == 1 {
            "topic"
          } else {
            "source_discussion_post"
          };
          let source_key = if source_post.post_number == 1 {
            source_post.topic_id.to_string()
          } else {
            source_post_id.to_string()
          };
          let target = if entity_type == "topic" {
            topic_mappings.get(&source_key).copied()
          } else {
            post_mappings.get(&source_key).copied()
          };
          (target, source_post.post_number == 1)
        }
        _ => {
          report.unsupported_bookmark_count += 1;
          continue;
        }
      };
      let Some(target_object) = target_object else {
        report.unresolved_bookmark_ids.push(bookmark.id);
        report.unresolved_interaction_ids.push(bookmark.id);
        continue;
      };
      let target_person = user_mappings.get(&bookmark.user_id.to_string()).copied();
      let Some(target_person) = target_person else {
        report.skipped_unmapped_actor_bookmark_ids.push(bookmark.id);
        continue;
      };
      let inserted = create_imported_bookmark(
        pool,
        run.id,
        &source_bookmark_id,
        lemmy_db_schema_file::PersonId(target_person as i32),
        target_object as i32,
        is_post,
        bookmark.created_at,
      )
      .await
      .map_err(convert_lemmy_error)
      .with_context(|| format!("failed to import Discourse bookmark {}", bookmark.id))?;
      if inserted {
        report.imported_bookmark_count += 1;
        bookmark_mappings.insert(source_bookmark_id, i64::from(target_object));
      } else {
        report.resumed_bookmark_count += 1;
      }
      if report.source_bookmark_count % 500 == 0 {
        eprintln!(
          "[import-interactions] Processed {} bookmarks ({} imported, {} resumed, {} unresolved)",
          report.source_bookmark_count,
          report.imported_bookmark_count,
          report.resumed_bookmark_count,
          report.unresolved_bookmark_ids.len(),
        );
      }
    }
    update_phase(
      pool,
      run.id,
      "interactions",
      Some(&format!(
        "likes:{action_cursor};bookmarks:{bookmark_cursor}"
      )),
      "running",
      (report.imported_vote_count
        + report.resumed_vote_count
        + report.imported_bookmark_count
        + report.resumed_bookmark_count) as i64,
    )
    .await
    .map_err(convert_lemmy_error)?;
  }
  report.unresolved_interaction_ids.sort_unstable();
  report.unresolved_interaction_ids.dedup();
  report.unresolved_like_action_ids.sort_unstable();
  report.unresolved_like_action_ids.dedup();
  report.unresolved_bookmark_ids.sort_unstable();
  report.unresolved_bookmark_ids.dedup();
  report.skipped_unmapped_actor_like_ids.sort_unstable();
  report.skipped_unmapped_actor_like_ids.dedup();
  report.skipped_unmapped_actor_bookmark_ids.sort_unstable();
  report.skipped_unmapped_actor_bookmark_ids.dedup();
  let unresolved = !report.unresolved_interaction_ids.is_empty();
  let skipped_unmapped_actors = !report.skipped_unmapped_actor_like_ids.is_empty()
    || !report.skipped_unmapped_actor_bookmark_ids.is_empty()
    || report.skipped_deleted_category_like_count > 0
    || report.skipped_deleted_category_bookmark_count > 0;
  report.import_run_status = if unresolved {
    "failed"
  } else if skipped_unmapped_actors {
    "completed_with_skips"
  } else {
    "completed"
  };
  update_phase(
    pool,
    run.id,
    "interactions",
    Some(&format!(
      "likes:{action_cursor};bookmarks:{bookmark_cursor}"
    )),
    if unresolved { "failed" } else { "completed" },
    (report.imported_vote_count
      + report.resumed_vote_count
      + report.imported_bookmark_count
      + report.resumed_bookmark_count) as i64,
  )
  .await
  .map_err(convert_lemmy_error)?;
  let durable_report = serde_json::json!({"interactions": report});
  store_run_report(pool, run.id, &durable_report)
    .await
    .map_err(convert_lemmy_error)?;
  set_run_status(pool, run.id, if unresolved { "failed" } else { "running" })
    .await
    .map_err(convert_lemmy_error)?;
  Ok(report)
}

pub async fn import_tags(
  source_database_url: &str,
  site_id: i32,
  source_fingerprint: &str,
  discourse_version: &str,
  schema_version: i64,
) -> Result<TagImportReport> {
  let mut source = AsyncPgConnection::establish(source_database_url)
    .await
    .context("failed to connect to the restored Discourse source database")?;
  let target_pool = build_db_pool().map_err(convert_lemmy_error)?;
  let pool = &mut DbPool::Pool(&target_pool);
  let site_id = LocalSiteId(site_id);
  let target_site = load_target_site(pool, site_id).await?;
  if target_site.federation_enabled {
    bail!("target site federation must be disabled before importing tags");
  }
  let protocol_and_hostname = format!(
    "{}://{}",
    SETTINGS.get_protocol_string(),
    target_site.hostname
  );
  let run = get_or_create_run(
    pool,
    site_id,
    source_fingerprint,
    discourse_version,
    schema_version,
  )
  .await
  .map_err(convert_lemmy_error)?;
  if !phase_completed(pool, run.id, "discussions")
    .await
    .map_err(convert_lemmy_error)?
  {
    bail!("import public discussions before importing tags");
  }
  set_run_status(pool, run.id, "running")
    .await
    .map_err(convert_lemmy_error)?;

  let source_rows = diesel::sql_query(
    "SELECT tt.topic_id, t.category_id, tg.id AS tag_id, tg.name \
     FROM topic_tags tt JOIN topics t ON t.id = tt.topic_id \
     JOIN tags tg ON tg.id = tt.tag_id \
     WHERE t.archetype <> 'private_message' AND t.deleted_at IS NULL \
       AND EXISTS (SELECT 1 FROM posts p WHERE p.topic_id = t.id \
         AND p.post_number = 1) \
     ORDER BY tt.topic_id, tt.tag_id",
  )
  .load::<SourceTopicTag>(&mut source)
  .await
  .context("failed to read Discourse topic tags")?;
  let mut rows_by_topic = BTreeMap::<i32, Vec<SourceTopicTag>>::new();
  for row in source_rows {
    rows_by_topic.entry(row.topic_id).or_default().push(row);
  }
  let mut report = TagImportReport {
    target_site_id: site_id.0,
    source_fingerprint_sha256: source_fingerprint.to_string(),
    source_topic_tag_count: 0,
    imported_tag_count: 0,
    resumed_tag_count: 0,
    imported_post_tag_count: 0,
    unresolved_topic_ids: Vec::new(),
    import_run_status: "running",
  };

  for (topic_id, source_tags) in rows_by_topic {
    report.source_topic_tag_count += source_tags.len();
    let Some(post_id) = read_mapping(pool, run.id, "topic", &topic_id.to_string())
      .await
      .map_err(convert_lemmy_error)?
    else {
      report.unresolved_topic_ids.push(topic_id);
      continue;
    };
    let post = Post::read(pool, PostId(post_id as i32))
      .await
      .map_err(convert_lemmy_error)?;
    let mut target_tag_ids = Vec::new();
    let mut reserved_names = CommunityTag::read_for_community(pool, post.community_id)
      .await
      .map_err(convert_lemmy_error)?
      .into_iter()
      .map(|tag| tag.name)
      .collect::<HashSet<_>>();

    for source_tag in source_tags {
      let Some(source_category_id) = source_tag.category_id else {
        report.unresolved_topic_ids.push(topic_id);
        continue;
      };
      let mapping_key = format!("{source_category_id}:{}", source_tag.tag_id);
      let tag_id = if let Some(mapped_id) = read_mapping(pool, run.id, "category_tag", &mapping_key)
        .await
        .map_err(convert_lemmy_error)?
      {
        report.resumed_tag_count += 1;
        mapped_id
      } else {
        let community = Community::read(pool, post.community_id)
          .await
          .map_err(convert_lemmy_error)?;
        let tag_name = unique_tag_name(&source_tag.name, source_tag.tag_id, &reserved_names);
        let display_name = source_tag.name.chars().take(255).collect::<String>();
        let actor_id = Url::parse(&format!(
          "{protocol_and_hostname}/c/{}/tag/{tag_name}",
          community.name
        ))?;
        let tag = create_imported_community_tag(
          pool,
          run.id,
          &mapping_key,
          &CommunityTagInsertForm {
            ap_id: actor_id.into(),
            name: tag_name.clone(),
            display_name: Some(display_name),
            summary: None,
            community_id: post.community_id,
            deleted: Some(false),
            color: Some(TagColor::Color01),
          },
        )
        .await
        .map_err(convert_lemmy_error)
        .with_context(|| format!("failed to import Discourse tag {}", source_tag.tag_id))?;
        reserved_names.insert(tag_name);
        report.imported_tag_count += 1;
        i64::from(tag.id.0)
      };
      record_mapping(
        pool,
        run.id,
        "topic_tag",
        &format!("{topic_id}:{}", source_tag.tag_id),
        tag_id,
      )
      .await
      .map_err(convert_lemmy_error)?;
      target_tag_ids.push(lemmy_db_schema_file::newtypes::CommunityTagId(
        tag_id as i32,
      ));
    }
    target_tag_ids.sort_unstable_by_key(|tag_id| tag_id.0);
    target_tag_ids.dedup_by_key(|tag_id| tag_id.0);
    if !target_tag_ids.is_empty() {
      PostCommunityTag::update(pool, &post, &target_tag_ids)
        .await
        .map_err(convert_lemmy_error)
        .with_context(|| format!("failed to assign imported tags to topic {topic_id}"))?;
      report.imported_post_tag_count += target_tag_ids.len();
    }
    update_phase(
      pool,
      run.id,
      "tags",
      Some(&topic_id.to_string()),
      "running",
      (report.imported_tag_count + report.resumed_tag_count) as i64,
    )
    .await
    .map_err(convert_lemmy_error)?;
  }

  report.unresolved_topic_ids.sort_unstable();
  report.unresolved_topic_ids.dedup();
  let unresolved = !report.unresolved_topic_ids.is_empty();
  report.import_run_status = if unresolved { "failed" } else { "completed" };
  update_phase(
    pool,
    run.id,
    "tags",
    None,
    if unresolved { "failed" } else { "completed" },
    (report.imported_tag_count + report.resumed_tag_count) as i64,
  )
  .await
  .map_err(convert_lemmy_error)?;
  store_run_report(pool, run.id, &serde_json::json!({"tags": report}))
    .await
    .map_err(convert_lemmy_error)?;
  set_run_status(pool, run.id, if unresolved { "failed" } else { "running" })
    .await
    .map_err(convert_lemmy_error)?;
  Ok(report)
}

pub async fn import_media(
  archive: &std::path::Path,
  source_database_url: &str,
  site_id: i32,
  source_fingerprint: &str,
  discourse_version: &str,
  schema_version: i64,
  archived_upload_file_count: usize,
) -> Result<MediaImportReport> {
  const MAX_IMAGE_BYTES: u64 = 268_435_456;
  const MAX_ATTACHMENT_BYTES: u64 = 1_073_741_824;
  let mut source = AsyncPgConnection::establish(source_database_url)
    .await
    .context("failed to connect to the restored Discourse source database")?;
  let target_pool = build_db_pool().map_err(convert_lemmy_error)?;
  let pool = &mut DbPool::Pool(&target_pool);
  let site_id = LocalSiteId(site_id);
  let target_site = load_target_site(pool, site_id).await?;
  if target_site.federation_enabled {
    bail!("target site federation must be disabled before importing media");
  }
  let run = get_or_create_run(
    pool,
    site_id,
    source_fingerprint,
    discourse_version,
    schema_version,
  )
  .await
  .map_err(convert_lemmy_error)?;
  if !phase_completed(pool, run.id, "discussions")
    .await
    .map_err(convert_lemmy_error)?
  {
    bail!("import public discussions before importing media");
  }
  if !phase_completed(pool, run.id, "private_messages")
    .await
    .map_err(convert_lemmy_error)?
  {
    bail!("import private messages before importing media");
  }
  set_run_status(pool, run.id, "running")
    .await
    .map_err(convert_lemmy_error)?;

  let _ = rustls::crypto::ring::default_provider().install_default();

  // import-all passes the extracted staging directory here. Treating it like
  // an archive path yields an empty member list because its temp name is not
  // the original `.tar.gz` filename, silently preventing every upload.
  let members = if archive.is_dir()
    || archive
      .file_name()
      .and_then(|name| name.to_str())
      .is_some_and(|name| name.ends_with(".tar.gz"))
  {
    super::list_tar_members(archive)?
  } else {
    Vec::new()
  };
  let uploads = diesel::sql_query(
    "SELECT id, user_id, original_filename, filesize, url, sha1, extension, secure, \
     access_control_post_id FROM uploads ORDER BY id",
  )
  .load::<SourceUpload>(&mut source)
  .await
  .context("failed to read Discourse upload rows")?;
  eprintln!(
    "[import-media] Found {} archive files and {} source upload records.",
    members
      .iter()
      .filter(|member| member.starts_with("uploads/") && !member.ends_with('/'))
      .count(),
    uploads.len(),
  );
  let archive_upload_index = ArchiveUploadIndex::new(&members);
  let mut upload_mappings = load_import_mapping_cache(pool, run.id, "upload").await?;
  let file_upload_mappings = load_import_mapping_cache(pool, run.id, "file_upload").await?;
  let user_mappings = load_import_mapping_cache(pool, run.id, "user").await?;
  // Read optimized image URLs in one query. Querying once per upload becomes a
  // large serial round-trip cost on archives with many images.
  let optimized_image_variants =
    diesel::sql_query("SELECT upload_id, url FROM optimized_images ORDER BY upload_id, id")
      .load::<SourceUploadVariant>(&mut source)
      .await
      .context("failed to read Discourse optimized upload image paths")?
      .into_iter()
      .fold(HashMap::<i32, Vec<String>>::new(), |mut variants, row| {
        variants.entry(row.upload_id).or_default().push(row.url);
        variants
      });
  let private_message_upload_ids = load_private_message_upload_ids(&mut source).await?;
  let public_post_upload_ids = load_public_post_upload_ids(&mut source).await?;
  let chat_upload_ids = load_chat_upload_ids(&mut source).await?;
  let avatar_upload_ids = diesel::sql_query(
    "SELECT DISTINCT uploaded_avatar_id AS upload_id FROM users WHERE uploaded_avatar_id IS NOT NULL",
  )
  .load::<SourceUploadId>(&mut source)
  .await
  .context("failed to read Discourse avatar upload references")?
  .into_iter()
  .map(|upload| upload.upload_id)
  .collect::<HashSet<_>>();
  let protected_targets = load_protected_upload_targets(&mut source).await?;
  let pictrs = SETTINGS.pictrs().map_err(convert_lemmy_error)?;
  let image_endpoint = format!("{}/image", pictrs.url.as_str().trim_end_matches('/'));
  let client = reqwest::Client::builder()
    .build()
    .context("failed to create the pict-rs upload client")?;
  let s3_storage = SETTINGS
    .s3()
    .map(|config| (build_s3_client(&config), config.bucket));
  let mut report = MediaImportReport {
    target_site_id: site_id.0,
    source_fingerprint_sha256: source_fingerprint.to_string(),
    source_upload_count: uploads.len(),
    archived_upload_file_count,
    imported_image_count: 0,
    resumed_image_count: 0,
    imported_attachment_count: 0,
    resumed_attachment_count: 0,
    retained_secure_upload_ids: Vec::new(),
    retained_non_image_upload_ids: Vec::new(),
    retained_upload_manifest: Vec::new(),
    missing_archive_upload_ids: Vec::new(),
    invalid_upload_ids: Vec::new(),
    unresolved_content_source_post_ids: Vec::new(),
    unresolved_private_message_source_post_ids: Vec::new(),
    unresolved_protected_upload_ids: Vec::new(),
    rewritten_avatar_count: 0,
    unresolved_avatar_source_user_ids: Vec::new(),
    rewritten_category_icon_count: 0,
    rewritten_category_banner_count: 0,
    unresolved_category_image_ids: Vec::new(),
    rewritten_source_post_count: 0,
    rewritten_media_reference_count: 0,
    import_run_status: "running",
  };
  let mut media_items = Vec::new();
  let mut all_source_tokens = Vec::new();
  for (index, upload) in uploads.iter().enumerate() {
    if index == 0 || (index + 1) % 500 == 0 || index + 1 == uploads.len() {
      eprintln!(
        "[import-media] Processed {}/{} uploads ({} images, {} attachments, {} missing from archive, {} invalid)",
        index + 1,
        uploads.len(),
        report.imported_image_count + report.resumed_image_count,
        report.imported_attachment_count + report.resumed_attachment_count,
        report.missing_archive_upload_ids.len(),
        report.invalid_upload_ids.len(),
      );
    }
    let target_scopes = protected_targets
      .get(&upload.id)
      .cloned()
      .unwrap_or_default();
    let has_private_reference = target_scopes.iter().any(|scope| {
      matches!(
        scope,
        SourceProtectedTarget::PrivatePost(_) | SourceProtectedTarget::ChatMessage(_, _)
      )
    });
    let has_post_reference = target_scopes
      .iter()
      .any(|scope| matches!(scope, SourceProtectedTarget::Post(_)));
    let access_control_is_mapped = upload.access_control_post_id.is_some_and(|source_post_id| {
      target_scopes.iter().any(|scope| matches!(scope, SourceProtectedTarget::Post(post_id) if i64::from(*post_id) == source_post_id))
    });
    let has_unmappable_secure_rule =
      upload.secure && target_scopes.is_empty() && upload.access_control_post_id.is_none();
    if has_unmappable_secure_rule {
      report.unresolved_protected_upload_ids.push(upload.id);
    }
    let is_public = !upload.secure
      && upload.access_control_post_id.is_none()
      && !has_private_reference
      && !chat_upload_ids.contains(&upload.id)
      && (!private_message_upload_ids.contains(&upload.id)
        || public_post_upload_ids.contains(&upload.id)
        || avatar_upload_ids.contains(&upload.id));
    let is_protected = !is_public || has_private_reference || has_post_reference;
    if (upload.access_control_post_id.is_some() && !access_control_is_mapped)
      || (upload.secure && !has_private_reference && !has_post_reference)
    {
      report.unresolved_protected_upload_ids.push(upload.id);
    }
    if is_protected && target_scopes.is_empty() {
      report.unresolved_protected_upload_ids.push(upload.id);
    }
    let source_sha1 = upload_source_sha1(upload);
    let mut source_tokens = upload_source_reference_tokens(upload);
    for variant_url in optimized_image_variants
      .get(&upload.id)
      .into_iter()
      .flatten()
    {
      source_tokens.push(variant_url.clone());
      if let Some(path) = upload_url_path(variant_url) {
        source_tokens.push(path);
      }
    }
    source_tokens.sort_by(|left, right| right.len().cmp(&left.len()).then(left.cmp(right)));
    source_tokens.dedup();
    all_source_tokens.extend(source_tokens.iter().cloned());
    let archive_member = find_archive_upload_member(
      &upload.url,
      upload.id,
      source_sha1.as_deref(),
      upload.extension.as_deref(),
      &upload.original_filename,
      &archive_upload_index,
    );
    let extension = upload
      .extension
      .as_deref()
      .or_else(|| {
        Path::new(&upload.original_filename)
          .extension()
          .and_then(|e| e.to_str())
      })
      .unwrap_or_default()
      .trim_start_matches('.')
      .to_ascii_lowercase();
    if !matches!(
      extension.as_str(),
      "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "bmp"
    ) {
      let owner_id = user_mappings.get(&upload.user_id.to_string()).copied();
      let mut imported = false;
      if !target_site.file_upload_disabled
        && upload.filesize > 0
        && upload.filesize <= target_site.file_max_upload_size_bytes
        && owner_id.is_some()
        && let (Some(member), Some((storage, bucket))) = (archive_member.as_deref(), &s3_storage)
        && let Ok(bytes) = super::read_archive_member(archive, member, MAX_ATTACHMENT_BYTES)
        && bytes.len() as i64 == upload.filesize
      {
        let sha1 = hex::encode(<Sha1 as Sha1Digest>::digest(&bytes));
        if source_sha1
          .as_deref()
          .is_none_or(|expected| expected.eq_ignore_ascii_case(&sha1))
          && let Some(content_type) = infer::get(&bytes).map(|kind| kind.mime_type().to_string())
          // Images and videos use pict-rs's media endpoint. Generic file
          // uploads intentionally accept only other MIME families, matching
          // the public file upload route's policy.
          && !content_type.starts_with("image/")
          && !content_type.starts_with("video/")
          && (target_site.file_allowed_mime_types.is_empty()
            || target_site
              .file_allowed_mime_types
              .iter()
              .any(|allowed| allowed == &content_type))
        {
          let owner_id = owner_id.context("mapped file owner is missing")?;
          let object = ensure_generic_file_object(
            pool,
            storage,
            bucket,
            bytes,
            upload.filesize,
            &content_type,
          )
          .await?;
          if let Some(reference_id) = file_upload_mappings.get(&upload.id.to_string()).copied() {
            let reference = diesel::sql_query(
              "SELECT fr.id, fr.public_id::text, fo.content_hash FROM file_reference fr \
               JOIN file_object fo ON fo.id = fr.file_id \
               WHERE fr.id = $1 AND fr.local_site_id = $2",
            )
            .bind::<Integer, _>(reference_id as i32)
            .bind::<Integer, _>(site_id.0)
            .get_result::<TargetFileReference>(&mut get_conn(pool).await?)
            .await
            .context("mapped generic file reference is missing")?;
            if reference.content_hash != object.content_hash {
              bail!(
                "mapped generic file reference no longer matches source upload {}",
                upload.id
              );
            }
            let filename = safe_import_filename(&upload.original_filename);
            let target_url = format!(
              "{}://{}/api/v4/file/{}/{}",
              SETTINGS.get_protocol_string(),
              target_site.hostname,
              reference.public_id,
              urlencoding::encode(&filename)
            );
            diesel::sql_query("UPDATE file_reference SET is_public = $1 WHERE id = $2")
              .bind::<Bool, _>(is_public)
              .bind::<Integer, _>(reference.id)
              .execute(&mut get_conn(pool).await?)
              .await
              .context("failed to apply imported file visibility")?;
            if is_protected {
              let scopes = load_source_protected_scopes(&mut source, upload.id).await?;
              for scope in scopes {
                bind_imported_media_scope(
                  &mut source,
                  pool,
                  site_id,
                  run.id,
                  scope,
                  Some(reference.id),
                  None,
                )
                .await?;
              }
            }
            media_items.push(ImportedMediaItem {
              source_upload_id: upload.id,
              media_id: None,
              file_reference_id: Some(reference.id),
              media_reference_id: None,
              is_protected,
              target_url,
              replacements: source_tokens,
            });
            report.resumed_attachment_count += 1;
            continue;
          }
          let filename = safe_import_filename(&upload.original_filename);
          let target_owner_id = lemmy_db_schema_file::PersonId(owner_id as i32);
          let existing_reference = diesel::sql_query(
            "SELECT fr.id, fr.public_id::text, fo.content_hash FROM file_reference fr \
             JOIN file_object fo ON fo.id = fr.file_id WHERE fr.local_site_id = $1 \
             AND fr.file_id = $2 AND fr.owner_person_id = $3 \
             AND fr.original_filename = $4 AND fr.is_public = $5 LIMIT 1",
          )
          .bind::<Integer, _>(site_id.0)
          .bind::<Integer, _>(object.id.0)
          .bind::<Integer, _>(target_owner_id.0)
          .bind::<Text, _>(&filename)
          .bind::<Bool, _>(is_public)
          .get_result::<TargetFileReference>(&mut get_conn(pool).await?)
          .await
          .optional()
          .context("failed to look up an existing imported file reference")?;
          let reference = if let Some(reference) = existing_reference {
            reference
          } else {
            let created = FileReference::create(
              pool,
              &FileReferenceInsertForm {
                public_id: Uuid::new_v4(),
                local_site_id: site_id,
                file_id: object.id,
                owner_person_id: target_owner_id,
                original_filename: filename.clone(),
                is_public,
              },
            )
            .await
            .map_err(convert_lemmy_error)?;
            TargetFileReference {
              id: created.id,
              public_id: created.public_id.to_string(),
              content_hash: object.content_hash.clone(),
            }
          };
          record_mapping(
            pool,
            run.id,
            "file_upload",
            &upload.id.to_string(),
            i64::from(reference.id),
          )
          .await
          .map_err(convert_lemmy_error)?;
          if is_protected {
            let scopes = load_source_protected_scopes(&mut source, upload.id).await?;
            for scope in scopes {
              bind_imported_media_scope(
                &mut source,
                pool,
                site_id,
                run.id,
                scope,
                Some(reference.id),
                None,
              )
              .await?;
            }
          }
          let target_url = format!(
            "{}://{}/api/v4/file/{}/{}",
            SETTINGS.get_protocol_string(),
            target_site.hostname,
            reference.public_id,
            urlencoding::encode(&filename)
          );
          media_items.push(ImportedMediaItem {
            source_upload_id: upload.id,
            media_id: None,
            file_reference_id: Some(reference.id),
            media_reference_id: None,
            is_protected,
            target_url,
            replacements: source_tokens,
          });
          report.imported_attachment_count += 1;
          imported = true;
        }
      }
      if !imported {
        report.retained_non_image_upload_ids.push(upload.id);
        if is_protected {
          report.unresolved_protected_upload_ids.push(upload.id);
        }
        report.retained_upload_manifest.push(RetainedUpload {
          source_upload_id: upload.id,
          original_filename: upload.original_filename.clone(),
          source_url: upload.url.clone(),
          archive_member,
          filesize_bytes: upload.filesize,
          reason: if target_site.file_upload_disabled || s3_storage.is_none() {
            "generic file storage is disabled or unavailable"
          } else {
            "file is not in the archive, exceeds policy, has an unsupported type, or has no mapped owner"
          },
        });
      }
      continue;
    }
    let Some(member) = archive_member else {
      report.missing_archive_upload_ids.push(upload.id);
      if is_protected {
        report.unresolved_protected_upload_ids.push(upload.id);
      }
      continue;
    };
    if upload.filesize < 0 || upload.filesize as u64 > MAX_IMAGE_BYTES {
      report.invalid_upload_ids.push(upload.id);
      if is_protected {
        report.unresolved_protected_upload_ids.push(upload.id);
      }
      continue;
    }
    let bytes = match super::read_archive_member(archive, &member, MAX_IMAGE_BYTES) {
      Ok(bytes) if bytes.len() as i64 == upload.filesize => bytes,
      _ => {
        report.invalid_upload_ids.push(upload.id);
        if is_protected {
          report.unresolved_protected_upload_ids.push(upload.id);
        }
        continue;
      }
    };
    let actual_sha1 = <Sha1 as Sha1Digest>::digest(&bytes);
    let source_sha1_hex = hex::encode(actual_sha1);
    if source_sha1
      .as_deref()
      .is_some_and(|expected| !expected.eq_ignore_ascii_case(&source_sha1_hex))
    {
      report.invalid_upload_ids.push(upload.id);
      if is_protected {
        report.unresolved_protected_upload_ids.push(upload.id);
      }
      continue;
    }
    let content_hash = hex::encode(<Sha256 as Sha2Digest>::digest(&bytes));
    let existing_target_id = upload_mappings.get(&upload.id.to_string()).copied();
    let (media, resumed) = if let Some(target_id) = existing_target_id {
      let media =
        diesel::sql_query("SELECT id, canonical_pictrs_alias FROM media_object WHERE id = $1")
          .bind::<BigInt, _>(target_id)
          .get_result::<TargetMediaObject>(&mut get_conn(pool).await?)
          .await
          .context("mapped target media object no longer exists")?;
      if is_protected {
        let reference_id = ensure_protected_media_reference(pool, site_id, media.id).await?;
        for scope in &target_scopes {
          bind_imported_media_scope(
            &mut source,
            pool,
            site_id,
            run.id,
            scope.clone(),
            None,
            Some(media.id),
          )
          .await?;
        }
        media_items.push(ImportedMediaItem {
          source_upload_id: upload.id,
          media_id: Some(media.id),
          file_reference_id: None,
          media_reference_id: Some(reference_id),
          is_protected: true,
          target_url: format!(
            "{}://{}/api/v4/image/{}",
            SETTINGS.get_protocol_string(),
            target_site.hostname,
            media.canonical_pictrs_alias
          ),
          replacements: source_tokens.clone(),
        });
      }
      (media, true)
    } else if let Some(media) = MediaObject::read_by_hash(pool, &content_hash)
      .await
      .map_err(convert_lemmy_error)?
    {
      // Reuse content already imported under another source upload ID. Looking
      // up the content hash before pict-rs avoids transferring duplicate bytes.
      record_mapping(pool, run.id, "upload", &upload.id.to_string(), media.id)
        .await
        .map_err(convert_lemmy_error)?;
      upload_mappings.insert(upload.id.to_string(), media.id);
      (
        TargetMediaObject {
          id: media.id,
          canonical_pictrs_alias: media.canonical_pictrs_alias,
        },
        true,
      )
    } else {
      let file_name = Path::new(&upload.original_filename)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("imported-image");
      let part = reqwest::multipart::Part::bytes(bytes.clone())
        .file_name(file_name.to_string())
        .mime_str("application/octet-stream")?;
      let response = client
        .post(&image_endpoint)
        .query(&[
          ("allow_video", "false"),
          ("allow_animation", "true"),
          ("max_width", "32768"),
          ("max_height", "32768"),
          ("max_area", "80000000"),
          ("max_frame_count", "400"),
          // pict-rs applies this preprocessing before saving the upload. Keep
          // the original aspect ratio while bounding stored image dimensions.
          ("resize", "8192"),
        ])
        .multipart(reqwest::multipart::Form::new().part("images[]", part))
        .send()
        .await;
      let response = match response {
        Ok(response) => response,
        Err(error) => {
          eprintln!(
            "[import-media] pict-rs request failed for upload {} ({}): {error:#}",
            upload.id, upload.original_filename
          );
          report.invalid_upload_ids.push(upload.id);
          continue;
        }
      };
      let status = response.status();
      let Ok(response_body) = response.bytes().await else {
        eprintln!(
          "[import-media] Could not read pict-rs response for upload {} ({})",
          upload.id, upload.original_filename
        );
        report.invalid_upload_ids.push(upload.id);
        continue;
      };
      if !status.is_success() {
        let response_text = String::from_utf8_lossy(&response_body);
        eprintln!(
          "[import-media] pict-rs rejected upload {} ({}), HTTP {status}: {}",
          upload.id,
          upload.original_filename,
          response_text.chars().take(500).collect::<String>()
        );
        report.invalid_upload_ids.push(upload.id);
        continue;
      }
      let pictrs_response = match serde_json::from_slice::<PictrsUploadResponse>(&response_body) {
        Ok(response) => response,
        Err(error) => {
          eprintln!(
            "[import-media] Invalid pict-rs response for upload {} ({}): {error}",
            upload.id, upload.original_filename
          );
          report.invalid_upload_ids.push(upload.id);
          continue;
        }
      };
      let Some(image) = pictrs_response.files.into_iter().next() else {
        eprintln!(
          "[import-media] pict-rs returned no image for upload {} ({}): {}",
          upload.id, upload.original_filename, pictrs_response.msg
        );
        report.invalid_upload_ids.push(upload.id);
        continue;
      };
      let pictrs_alias = image.file;
      let media_form = MediaObjectInsertForm {
        content_hash,
        canonical_pictrs_alias: pictrs_alias.clone(),
        size_bytes: upload.filesize,
        width: i32::from(image.details.width),
        height: i32::from(image.details.height),
        content_type: image.details.content_type,
        blurhash: image.details.blurhash,
      };
      let (media, created) = MediaObject::create_or_read(pool, &media_form)
        .await
        .map_err(convert_lemmy_error)?;
      if !created && media.canonical_pictrs_alias != pictrs_alias {
        delete_pictrs_alias(
          &client,
          &pictrs.url,
          pictrs.api_key.as_deref(),
          &pictrs_alias,
        )
        .await;
      }
      record_mapping(pool, run.id, "upload", &upload.id.to_string(), media.id)
        .await
        .map_err(convert_lemmy_error)?;
      upload_mappings.insert(upload.id.to_string(), media.id);
      (
        TargetMediaObject {
          id: media.id,
          canonical_pictrs_alias: media.canonical_pictrs_alias,
        },
        false,
      )
    };
    let owner_person_id = user_mappings
      .get(&upload.user_id.to_string())
      .copied()
      .map(|id| lemmy_db_schema_file::PersonId(id as i32));
    if is_public {
      MediaReference::ensure(
        pool,
        &MediaReferenceInsertForm {
          local_site_id: site_id,
          media_id: media.id,
          owner_person_id,
          post_id: None,
          purpose: "other".to_string(),
        },
      )
      .await
      .map_err(convert_lemmy_error)?;
    }
    let media_reference_id = if is_protected {
      Some(ensure_protected_media_reference(pool, site_id, media.id).await?)
    } else {
      None
    };
    if is_protected {
      for scope in &target_scopes {
        bind_imported_media_scope(
          &mut source,
          pool,
          site_id,
          run.id,
          scope.clone(),
          None,
          Some(media.id),
        )
        .await?;
      }
    }
    if resumed {
      report.resumed_image_count += 1;
    } else {
      report.imported_image_count += 1;
    }
    let target_url = format!(
      "{}://{}/api/v4/image/{}",
      SETTINGS.get_protocol_string(),
      target_site.hostname,
      media.canonical_pictrs_alias
    );
    media_items.push(ImportedMediaItem {
      source_upload_id: upload.id,
      media_id: Some(media.id),
      file_reference_id: None,
      media_reference_id,
      is_protected,
      target_url,
      replacements: source_tokens,
    });
  }
  media_items.sort_by(|left, right| {
    let left_len = left
      .replacements
      .iter()
      .map(String::len)
      .max()
      .unwrap_or_default();
    let right_len = right
      .replacements
      .iter()
      .map(String::len)
      .max()
      .unwrap_or_default();
    right_len.cmp(&left_len)
  });

  rewrite_imported_media_references(
    &mut source,
    pool,
    run.id,
    site_id,
    &media_items,
    &all_source_tokens,
    &mut report,
  )
  .await
  .context("failed to rewrite media references in imported posts")?;
  let source_avatars = diesel::sql_query(
    "SELECT id AS user_id, uploaded_avatar_id FROM users WHERE uploaded_avatar_id IS NOT NULL ORDER BY id",
  )
  .load::<SourceAvatar>(&mut source)
  .await
  .context("failed to read Discourse user avatar references")?;
  for avatar in source_avatars {
    let source_user_id = avatar.user_id;
    let Some(target_person_id) = user_mappings.get(&source_user_id.to_string()).copied() else {
      report
        .unresolved_avatar_source_user_ids
        .push(source_user_id);
      continue;
    };
    let Some(target_media_id) = upload_mappings
      .get(&avatar.uploaded_avatar_id.to_string())
      .copied()
    else {
      report
        .unresolved_avatar_source_user_ids
        .push(source_user_id);
      continue;
    };
    let media =
      diesel::sql_query("SELECT id, canonical_pictrs_alias FROM media_object WHERE id = $1")
        .bind::<BigInt, _>(target_media_id)
        .get_result::<TargetMediaObject>(&mut get_conn(pool).await?)
        .await
        .context("mapped Discourse avatar media object no longer exists")?;
    let target_avatar_url = format!(
      "{}://{}/api/v4/image/{}",
      SETTINGS.get_protocol_string(),
      target_site.hostname,
      media.canonical_pictrs_alias
    );
    let updated = diesel::sql_query(
      "UPDATE person SET avatar = $1 WHERE id = $2 AND origin_local_site_id = $3",
    )
    .bind::<Text, _>(target_avatar_url)
    .bind::<Integer, _>(target_person_id as i32)
    .bind::<Integer, _>(site_id.0)
    .execute(&mut get_conn(pool).await?)
    .await
    .context("failed to attach imported media to a local user avatar")?;
    if updated == 1 {
      report.rewritten_avatar_count += 1;
    } else {
      report
        .unresolved_avatar_source_user_ids
        .push(source_user_id);
    }
  }
  let source_category_images = diesel::sql_query(
    "SELECT id AS category_id, uploaded_logo_id, uploaded_background_id \
     FROM categories WHERE uploaded_logo_id IS NOT NULL OR uploaded_background_id IS NOT NULL \
     ORDER BY id",
  )
  .load::<SourceCategoryImages>(&mut source)
  .await
  .context("failed to read Discourse category icon and banner references")?;
  for category_images in source_category_images {
    let Some(target_community_id) = read_mapping(
      pool,
      run.id,
      "category_community",
      &category_images.category_id.to_string(),
    )
    .await
    .map_err(convert_lemmy_error)?
    else {
      report
        .unresolved_category_image_ids
        .push(category_images.category_id);
      continue;
    };
    for (source_upload_id, field) in [
      (category_images.uploaded_logo_id, "icon"),
      (category_images.uploaded_background_id, "banner"),
    ] {
      let Some(source_upload_id) = source_upload_id else {
        continue;
      };
      let Some(target_media_id) =
        read_mapping(pool, run.id, "upload", &source_upload_id.to_string())
          .await
          .map_err(convert_lemmy_error)?
      else {
        report
          .unresolved_category_image_ids
          .push(category_images.category_id);
        continue;
      };
      let media =
        diesel::sql_query("SELECT id, canonical_pictrs_alias FROM media_object WHERE id = $1")
          .bind::<BigInt, _>(target_media_id)
          .get_result::<TargetMediaObject>(&mut get_conn(pool).await?)
          .await
          .context("mapped Discourse category image no longer exists")?;
      let target_image_url = format!(
        "{}://{}/api/v4/image/{}",
        SETTINGS.get_protocol_string(),
        target_site.hostname,
        media.canonical_pictrs_alias
      );
      let update_sql = match field {
        "icon" => "UPDATE community SET icon = $1 WHERE id = $2 AND origin_local_site_id = $3",
        "banner" => "UPDATE community SET banner = $1 WHERE id = $2 AND origin_local_site_id = $3",
        _ => unreachable!(),
      };
      let updated = diesel::sql_query(update_sql)
        .bind::<Text, _>(target_image_url)
        .bind::<Integer, _>(target_community_id as i32)
        .bind::<Integer, _>(site_id.0)
        .execute(&mut get_conn(pool).await?)
        .await
        .context("failed to attach imported media to a community image")?;
      if updated == 1 {
        if field == "icon" {
          report.rewritten_category_icon_count += 1;
        } else {
          report.rewritten_category_banner_count += 1;
        }
      } else {
        report
          .unresolved_category_image_ids
          .push(category_images.category_id);
      }
    }
  }
  report.retained_secure_upload_ids.sort_unstable();
  report.retained_secure_upload_ids.dedup();
  report.retained_non_image_upload_ids.sort_unstable();
  report.retained_non_image_upload_ids.dedup();
  report.missing_archive_upload_ids.sort_unstable();
  report.missing_archive_upload_ids.dedup();
  report.invalid_upload_ids.sort_unstable();
  report.invalid_upload_ids.dedup();
  report.unresolved_content_source_post_ids.sort_unstable();
  report.unresolved_content_source_post_ids.dedup();
  report
    .unresolved_private_message_source_post_ids
    .sort_unstable();
  report.unresolved_private_message_source_post_ids.dedup();
  report.unresolved_protected_upload_ids.sort_unstable();
  report.unresolved_protected_upload_ids.dedup();
  report.unresolved_avatar_source_user_ids.sort_unstable();
  report.unresolved_avatar_source_user_ids.dedup();
  report.unresolved_category_image_ids.sort_unstable();
  report.unresolved_category_image_ids.dedup();
  let unresolved = !report.unresolved_protected_upload_ids.is_empty()
    || !report.missing_archive_upload_ids.is_empty()
    || !report.retained_non_image_upload_ids.is_empty()
    || !report.invalid_upload_ids.is_empty()
    || !report.unresolved_content_source_post_ids.is_empty()
    || !report.unresolved_private_message_source_post_ids.is_empty();
  report.import_run_status = if unresolved { "failed" } else { "completed" };
  update_phase(
    pool,
    run.id,
    "media",
    None,
    if unresolved { "failed" } else { "completed" },
    (report.imported_image_count
      + report.resumed_image_count
      + report.imported_attachment_count
      + report.resumed_attachment_count) as i64,
  )
  .await
  .map_err(convert_lemmy_error)?;
  store_run_report(pool, run.id, &serde_json::json!({"media": report}))
    .await
    .map_err(convert_lemmy_error)?;
  set_run_status(pool, run.id, if unresolved { "failed" } else { "running" })
    .await
    .map_err(convert_lemmy_error)?;
  Ok(report)
}

async fn validate_discussion_relationships(
  source: &mut AsyncPgConnection,
  pool: &mut DbPool<'_>,
  run_id: i64,
  site_id: LocalSiteId,
  system_account_id: i32,
) -> Result<i64> {
  let mut invalid_count = 0_i64;
  let mut last_id = 0_i32;
  let source_parent_rows = diesel::sql_query(
    "SELECT id, topic_id, post_number, post_type, reply_to_post_number FROM posts",
  )
  .load::<SourceDiscussionParent>(source)
  .await
  .context("failed to preload source post parents for relationship validation")?;
  let source_posts_by_location = source_parent_rows
    .into_iter()
    .map(|post| ((post.topic_id, post.post_number), post))
    .collect::<HashMap<_, _>>();
  loop {
    let batch = diesel::sql_query(
      "SELECT p.id, p.topic_id, p.user_id, t.category_id, p.post_number, \
       p.reply_to_post_number \
       FROM posts p JOIN topics t ON t.id = p.topic_id \
       WHERE p.id > $1 AND t.archetype <> 'private_message' \
         AND (p.post_type IN (1, 2) OR p.post_number = 1) \
         AND (t.deleted_at IS NULL OR EXISTS (SELECT 1 FROM categories cat WHERE cat.id = t.category_id)) \
       ORDER BY p.id LIMIT 500",
    )
    .bind::<Integer, _>(last_id)
    .load::<SourceDiscussionRelation>(source)
    .await
    .context("failed to read source discussion relationships for validation")?;
    if batch.is_empty() {
      break;
    }
    last_id = batch.last().map_or(last_id, |row| row.id);
    let source_post_ids = batch.iter().map(|row| row.id).collect::<Vec<_>>();
    let topic_ids = batch.iter().map(|row| row.topic_id).collect::<Vec<_>>();
    let user_ids = batch.iter().map(|row| row.user_id).collect::<Vec<_>>();
    let category_ids = batch.iter().map(|row| row.category_id).collect::<Vec<_>>();
    let post_numbers = batch.iter().map(|row| row.post_number).collect::<Vec<_>>();
    let parent_source_post_ids = batch
      .iter()
      .map(|row| {
        resolve_importable_parent_source_id(
          row.topic_id,
          row.reply_to_post_number,
          &source_posts_by_location,
        )
      })
      .collect::<Vec<_>>();
    let invalid = diesel::sql_query(
      "WITH source_refs AS ( \
         SELECT * FROM unnest($3::integer[], $4::integer[], $5::integer[], \
           $6::integer[], $7::integer[], $8::integer[]) \
           AS r(source_post_id, topic_id, user_id, category_id, post_number, \
             parent_source_post_id) \
       ) \
       SELECT COUNT(*) AS count FROM source_refs r \
       LEFT JOIN discourse_import_mapping object_map ON object_map.run_id = $1 \
         AND object_map.entity_type = 'source_discussion_post' \
         AND object_map.source_id = r.source_post_id::text \
       LEFT JOIN discourse_import_mapping topic_map ON topic_map.run_id = $1 \
         AND topic_map.entity_type = 'topic' AND topic_map.source_id = r.topic_id::text \
       LEFT JOIN discourse_import_mapping user_map ON user_map.run_id = $1 \
         AND user_map.entity_type = 'user' AND user_map.source_id = r.user_id::text \
       LEFT JOIN discourse_import_mapping category_map ON category_map.run_id = $1 \
         AND category_map.entity_type = 'category_community' \
         AND category_map.source_id = r.category_id::text \
       LEFT JOIN discourse_import_mapping parent_map ON parent_map.run_id = $1 \
         AND parent_map.entity_type = 'source_discussion_post' \
         AND parent_map.source_id = r.parent_source_post_id::text \
       LEFT JOIN comment c ON c.id = object_map.target_id \
       WHERE object_map.target_id IS NULL OR topic_map.target_id IS NULL \
         OR category_map.target_id IS NULL \
         OR (r.post_number = 1 AND (topic_map.target_id IS NULL \
           OR NOT EXISTS (SELECT 1 FROM post p JOIN post_site ps ON ps.post_id = p.id \
             WHERE p.id = topic_map.target_id \
               AND p.creator_id = COALESCE(user_map.target_id, $9::bigint) \
               AND p.community_id = category_map.target_id \
               AND p.origin_local_site_id = $2 AND ps.local_site_id = $2))) \
         OR (r.post_number <> 1 AND (c.id IS NULL \
           OR c.post_id <> topic_map.target_id \
           OR c.creator_id <> COALESCE(user_map.target_id, $9::bigint) \
           OR c.community_id <> category_map.target_id \
           OR c.origin_local_site_id IS DISTINCT FROM $2 \
           OR NOT EXISTS (SELECT 1 FROM comment_site cs WHERE cs.local_site_id = $2 \
             AND cs.comment_id = c.id) \
           OR (r.parent_source_post_id IS NULL AND nlevel(c.path) <> 2) \
           OR (r.parent_source_post_id IS NOT NULL AND (parent_map.target_id IS NULL \
             OR subpath(c.path, nlevel(c.path) - 2, 1)::text <> parent_map.target_id::text))))",
    )
    .bind::<BigInt, _>(run_id)
    .bind::<Integer, _>(site_id.0)
    .bind::<Array<Integer>, _>(source_post_ids)
    .bind::<Array<Integer>, _>(topic_ids)
    .bind::<Array<Nullable<Integer>>, _>(user_ids)
    .bind::<Array<Nullable<Integer>>, _>(category_ids)
    .bind::<Array<Integer>, _>(post_numbers)
    .bind::<Array<Nullable<Integer>>, _>(parent_source_post_ids)
    .bind::<BigInt, _>(i64::from(system_account_id))
    .get_result::<CountResult>(&mut get_conn(pool).await?)
    .await
    .context("failed to validate mapped discussion relationships")?;
    invalid_count += invalid.count;
  }
  Ok(invalid_count)
}

async fn validate_category_memberships(
  source: &mut AsyncPgConnection,
  pool: &mut DbPool<'_>,
  run_id: i64,
) -> Result<i64> {
  let categories = diesel::sql_query("SELECT id, parent_category_id FROM categories ORDER BY id")
    .load::<SourceCategoryLink>(source)
    .await
    .context("failed to read source category hierarchy for validation")?;
  let mut children = std::collections::HashMap::<i32, Vec<i32>>::new();
  for category in &categories {
    if let Some(parent_id) = category.parent_category_id {
      children.entry(parent_id).or_default().push(category.id);
    }
  }
  let multi_mappings = diesel::sql_query(
    "SELECT source_id, target_id FROM discourse_import_mapping \
     WHERE run_id = $1 AND entity_type = 'category_multi_community'",
  )
  .bind::<BigInt, _>(run_id)
  .load::<TargetSourceMapping>(&mut get_conn(pool).await?)
  .await
  .context("failed to read mapped parent categories for validation")?;
  let multi_by_source = multi_mappings
    .iter()
    .filter_map(|mapping| {
      mapping
        .source_id
        .parse::<i32>()
        .ok()
        .map(|source_id| (source_id, mapping.target_id as i32))
    })
    .collect::<HashMap<_, _>>();
  let community_mappings = diesel::sql_query(
    "SELECT source_id, target_id FROM discourse_import_mapping \
     WHERE run_id = $1 AND entity_type = 'category_community'",
  )
  .bind::<BigInt, _>(run_id)
  .load::<TargetSourceMapping>(&mut get_conn(pool).await?)
  .await
  .context("failed to read mapped communities for category validation")?;
  let community_by_source = community_mappings
    .iter()
    .filter_map(|mapping| {
      mapping
        .source_id
        .parse::<i32>()
        .ok()
        .map(|source_id| (source_id, mapping.target_id as i32))
    })
    .collect::<HashMap<_, _>>();
  let multi_ids = multi_by_source.values().copied().collect::<Vec<_>>();
  let entries = if multi_ids.is_empty() {
    Vec::new()
  } else {
    diesel::sql_query(
      "SELECT multi_community_id, community_id FROM multi_community_entry \
       WHERE multi_community_id = ANY($1)",
    )
    .bind::<Array<Integer>, _>(multi_ids)
    .load::<TargetMultiCommunityEntry>(&mut get_conn(pool).await?)
    .await
    .context("failed to read target multi-community entries for validation")?
  };
  let entry_set = entries
    .into_iter()
    .map(|entry| (entry.multi_community_id, entry.community_id))
    .collect::<HashSet<_>>();

  let mut invalid_count = 0_i64;
  for category in &categories {
    let Some(descendant_ids) = children.get(&category.id) else {
      continue;
    };
    let Some(multi_id) = multi_by_source.get(&category.id).copied() else {
      invalid_count += 1;
      continue;
    };
    let mut stack = descendant_ids.clone();
    while let Some(descendant_id) = stack.pop() {
      if let Some(nested_children) = children.get(&descendant_id) {
        stack.extend(nested_children.iter().copied());
      }
      if let Some(community_id) = community_by_source.get(&descendant_id)
        && !entry_set.contains(&(multi_id, *community_id))
      {
        invalid_count += 1;
      }
    }
  }
  Ok(invalid_count)
}

pub async fn validate_import(
  source_database_url: &str,
  site_id: i32,
  source_fingerprint: &str,
  discourse_version: &str,
  schema_version: i64,
  archived_upload_file_count: usize,
) -> Result<ImportValidationReport> {
  let mut source = AsyncPgConnection::establish(source_database_url)
    .await
    .context("failed to connect to the restored Discourse source database")?;
  let target_pool = build_db_pool().map_err(convert_lemmy_error)?;
  let pool = &mut DbPool::Pool(&target_pool);
  let site_id = LocalSiteId(site_id);
  let target_site = load_target_site(pool, site_id).await?;
  if target_site.federation_enabled {
    bail!("target site federation must remain disabled through import validation");
  }
  let run = get_or_create_run(
    pool,
    site_id,
    source_fingerprint,
    discourse_version,
    schema_version,
  )
  .await
  .map_err(convert_lemmy_error)?;
  let interaction_skips = diesel::sql_query(
    "SELECT jsonb_array_length(COALESCE(report #> '{interactions,skipped_unmapped_actor_like_ids}', '[]'::jsonb))::bigint AS skipped_likes, \
     jsonb_array_length(COALESCE(report #> '{interactions,skipped_unmapped_actor_bookmark_ids}', '[]'::jsonb))::bigint AS skipped_bookmarks \
     FROM discourse_import_run WHERE id = $1",
  )
  .bind::<BigInt, _>(run.id)
  .get_result::<InteractionSkipCounts>(&mut get_conn(pool).await?)
  .await
  .context("failed to read intentionally skipped interaction actors")?;
  let invalid_discussion_relationship_count = validate_discussion_relationships(
    &mut source,
    pool,
    run.id,
    site_id,
    target_site.system_account,
  )
  .await?;
  let invalid_category_membership_count =
    validate_category_memberships(&mut source, pool, run.id).await?;
  let mut source_counts = BTreeMap::new();
  let queries = [
    ("users", "SELECT COUNT(*) AS count FROM users WHERE id > 0"),
    ("categories", "SELECT COUNT(*) AS count FROM categories"),
    (
      "parent_categories",
      "SELECT COUNT(*) AS count FROM categories c WHERE EXISTS \
       (SELECT 1 FROM categories child WHERE child.parent_category_id = c.id)",
    ),
    (
      "community_categories",
      "SELECT COUNT(*) AS count FROM categories c WHERE NOT EXISTS \
       (SELECT 1 FROM categories child WHERE child.parent_category_id = c.id) \
       OR EXISTS (SELECT 1 FROM topics t WHERE t.category_id = c.id AND t.deleted_at IS NULL)",
    ),
    (
      "public_topics",
      "SELECT COUNT(DISTINCT t.id) AS count FROM topics t JOIN posts p ON p.topic_id = t.id \
       WHERE t.archetype <> 'private_message' AND p.post_number = 1 \
         AND (t.deleted_at IS NULL OR EXISTS (SELECT 1 FROM categories c WHERE c.id = t.category_id))",
    ),
    (
      "public_posts",
      "SELECT COUNT(*) AS count FROM topics t JOIN posts p ON p.topic_id = t.id \
       WHERE t.archetype <> 'private_message' AND (p.post_type IN (1, 2) OR p.post_number = 1) \
         AND (t.deleted_at IS NULL OR EXISTS (SELECT 1 FROM categories c WHERE c.id = t.category_id))",
    ),
    (
      "private_message_posts",
      "SELECT COUNT(*) AS count FROM topics t JOIN posts p ON p.topic_id = t.id \
       WHERE t.archetype = 'private_message' AND p.post_type = 1",
    ),
    (
      "private_message_copies",
      "SELECT COALESCE(SUM(copy_count), 0)::bigint AS count FROM ( \
         SELECT p.id, GREATEST(COUNT(DISTINCT CASE \
           WHEN (p.user_id IS NULL OR participants.user_id <> p.user_id) \
             AND (participants.user_id <= 0 OR EXISTS (SELECT 1 FROM users u WHERE u.id = participants.user_id)) \
           THEN CASE WHEN participants.user_id > 0 THEN participants.user_id ELSE 0 END \
         END), 1) AS copy_count \
         FROM topics t JOIN posts p ON p.topic_id = t.id \
         LEFT JOIN LATERAL ( \
           SELECT user_id FROM topic_allowed_users WHERE topic_id = t.id \
           UNION SELECT gu.user_id FROM topic_allowed_groups tag \
             JOIN group_users gu ON gu.group_id = tag.group_id WHERE tag.topic_id = t.id \
           UNION SELECT user_id FROM posts WHERE topic_id = t.id \
         ) participants ON TRUE \
         WHERE t.archetype = 'private_message' AND p.post_type = 1 \
         GROUP BY p.id \
       ) per_recipient",
    ),
    (
      "active_likes",
      "SELECT COUNT(*) AS count FROM post_actions pa JOIN posts p ON p.id = pa.post_id \
       JOIN topics t ON t.id = p.topic_id WHERE pa.deleted_at IS NULL \
       AND pa.post_action_type_id = 2 AND t.archetype <> 'private_message' \
       AND (p.post_type IN (1, 2) OR p.post_number = 1) \
       AND (t.deleted_at IS NULL OR EXISTS (SELECT 1 FROM categories c WHERE c.id = t.category_id))",
    ),
    (
      "supported_bookmarks",
      "SELECT COUNT(*) AS count FROM bookmarks b WHERE \
       (b.bookmarkable_type = 'Topic' AND EXISTS (SELECT 1 FROM topics t \
        WHERE t.id = b.bookmarkable_id AND t.archetype <> 'private_message' \
          AND (t.deleted_at IS NULL OR EXISTS (SELECT 1 FROM categories c WHERE c.id = t.category_id)))) \
       OR (b.bookmarkable_type = 'Post' AND EXISTS (SELECT 1 FROM posts p JOIN topics t \
        ON t.id = p.topic_id WHERE p.id = b.bookmarkable_id \
        AND (p.post_type IN (1, 2) OR p.post_number = 1) AND t.archetype <> 'private_message' \
        AND (t.deleted_at IS NULL OR EXISTS (SELECT 1 FROM categories c WHERE c.id = t.category_id))))",
    ),
    ("upload_records", "SELECT COUNT(*) AS count FROM uploads"),
    (
      "public_topic_tags",
      "SELECT COUNT(*) AS count FROM topic_tags tt JOIN topics t ON t.id = tt.topic_id \
       WHERE t.archetype <> 'private_message' AND t.deleted_at IS NULL \
       AND EXISTS (SELECT 1 FROM posts p WHERE p.topic_id = t.id \
         AND p.post_number = 1) \
       AND EXISTS (SELECT 1 FROM categories c WHERE c.id = t.category_id)",
    ),
  ];
  for (name, query) in queries {
    let result = diesel::sql_query(query)
      .get_result::<CountResult>(&mut source)
      .await
      .with_context(|| format!("failed to count source {name}"))?;
    source_counts.insert(name.to_string(), result.count);
  }
  let chat_tables = diesel::sql_query(
    "SELECT to_regclass('public.chat_messages') IS NOT NULL AS has_messages, \
     to_regclass('public.chat_channels') IS NOT NULL AS has_channels, \
     to_regclass('public.direct_message_channels') IS NOT NULL AS has_dm_channels, \
     to_regclass('public.direct_message_users') IS NOT NULL AS has_dm_users",
  )
  .get_result::<SourceChatTables>(&mut source)
  .await
  .context("failed to inspect optional Discourse Chat tables during validation")?;
  let (chat_message_count, chat_message_copy_count) = if chat_tables.has_messages
    && chat_tables.has_channels
    && chat_tables.has_dm_channels
    && chat_tables.has_dm_users
  {
    #[derive(QueryableByName)]
    struct ChatCounts {
      #[diesel(sql_type = BigInt)]
      messages: i64,
      #[diesel(sql_type = BigInt)]
      copies: i64,
    }
    let result = diesel::sql_query(
      "SELECT COUNT(*)::bigint AS messages, COALESCE(SUM(GREATEST(recipient_count, 1)), 0)::bigint AS copies \
       FROM (SELECT m.id, COUNT(DISTINCT CASE \
         WHEN (m.user_id IS NULL OR dmu.user_id <> m.user_id) \
           AND (dmu.user_id <= 0 OR EXISTS (SELECT 1 FROM users u WHERE u.id = dmu.user_id)) \
         THEN CASE WHEN dmu.user_id > 0 THEN dmu.user_id ELSE 0 END \
       END) AS recipient_count \
         FROM chat_messages m \
         JOIN chat_channels cc ON cc.id = m.chat_channel_id AND cc.chatable_type = 'DirectMessage' \
         JOIN direct_message_channels dmc ON dmc.id = cc.chatable_id \
         LEFT JOIN direct_message_users dmu ON dmu.direct_message_channel_id = dmc.id \
         GROUP BY m.id) direct_messages",
    )
    .get_result::<ChatCounts>(&mut source)
    .await
    .context("failed to count Discourse direct-message chat rows")?;
    (result.messages, result.copies)
  } else {
    (0, 0)
  };
  source_counts.insert("chat_direct_messages".to_string(), chat_message_count);
  source_counts.insert(
    "chat_direct_message_copies".to_string(),
    chat_message_copy_count,
  );

  let mut mapped_counts = BTreeMap::new();
  for entity_type in [
    "user",
    "category_community",
    "category_multi_community",
    "topic",
    "source_discussion_post",
    "private_message",
    "private_message_sender",
    "private_message_recipient",
    "like",
    "like_actor",
    "bookmark",
    "bookmark_actor",
    "category_tag",
    "topic_tag",
    "upload",
    "file_upload",
  ] {
    let result = diesel::sql_query(
      "SELECT COUNT(*) AS count FROM discourse_import_mapping \
       WHERE run_id = $1 AND entity_type = $2",
    )
    .bind::<BigInt, _>(run.id)
    .bind::<Text, _>(entity_type)
    .get_result::<CountResult>(&mut get_conn(pool).await?)
    .await
    .with_context(|| format!("failed to count target mappings for {entity_type}"))?;
    mapped_counts.insert(entity_type.to_string(), result.count);
  }

  let mut invalid_target_reference_counts = BTreeMap::new();
  let invalid_queries = [
    (
      "users",
      "SELECT COUNT(*) AS count FROM discourse_import_mapping m \
       LEFT JOIN person p ON p.id = m.target_id \
       LEFT JOIN local_user lu ON lu.person_id = p.id \
       WHERE m.run_id = $1 AND m.entity_type = 'user' AND \
       (p.id IS NULL OR p.origin_local_site_id IS DISTINCT FROM $2 \
        OR lu.person_id IS NULL OR lu.local_site_id <> $2 \
        OR NOT EXISTS (SELECT 1 FROM person_site ps WHERE ps.local_site_id = $2 AND ps.person_id = p.id))",
    ),
    (
      "communities",
      "SELECT COUNT(*) AS count FROM discourse_import_mapping m \
       LEFT JOIN community c ON c.id = m.target_id \
       WHERE m.run_id = $1 AND m.entity_type = 'category_community' AND \
       (c.id IS NULL OR c.origin_local_site_id IS DISTINCT FROM $2 \
        OR NOT EXISTS (SELECT 1 FROM community_site cs WHERE cs.local_site_id = $2 AND cs.community_id = c.id))",
    ),
    (
      "multi_communities",
      "SELECT COUNT(*) AS count FROM discourse_import_mapping m \
       LEFT JOIN multi_community mc ON mc.id = m.target_id \
       WHERE m.run_id = $1 AND m.entity_type = 'category_multi_community' AND \
       (mc.id IS NULL OR mc.origin_local_site_id IS DISTINCT FROM $2 \
        OR NOT EXISTS (SELECT 1 FROM multi_community_site ms WHERE ms.local_site_id = $2 AND ms.multi_community_id = mc.id))",
    ),
    (
      "topics",
      "SELECT COUNT(*) AS count FROM discourse_import_mapping m \
       LEFT JOIN post p ON p.id = m.target_id \
       WHERE m.run_id = $1 AND m.entity_type = 'topic' AND \
       (p.id IS NULL OR p.origin_local_site_id IS DISTINCT FROM $2 \
        OR NOT EXISTS (SELECT 1 FROM post_site ps WHERE ps.local_site_id = $2 AND ps.post_id = p.id))",
    ),
    (
      "private_messages",
      "SELECT COUNT(*) AS count FROM discourse_import_mapping m \
       LEFT JOIN private_message pm ON pm.id = m.target_id \
       WHERE m.run_id = $1 AND m.entity_type = 'private_message' AND \
       (pm.id IS NULL OR pm.origin_local_site_id IS DISTINCT FROM $2 \
        OR NOT EXISTS (SELECT 1 FROM private_message_site ps WHERE ps.local_site_id = $2 \
          AND ps.private_message_id = pm.id AND ps.role IN ('sender', 'both')) \
        OR NOT EXISTS (SELECT 1 FROM private_message_site pr WHERE pr.local_site_id = $2 \
          AND pr.private_message_id = pm.id AND pr.role IN ('recipient', 'both')) \
        OR NOT EXISTS (SELECT 1 FROM discourse_import_mapping sm WHERE sm.run_id = m.run_id \
          AND sm.entity_type = 'private_message_sender' \
          AND sm.source_id IN (split_part(m.source_id, ':', 2), \
            '0:' || split_part(m.source_id, ':', 2)) \
          AND sm.target_id = pm.creator_id) \
        OR NOT EXISTS (SELECT 1 FROM discourse_import_mapping rm WHERE rm.run_id = m.run_id \
          AND rm.entity_type = 'private_message_recipient' AND rm.source_id = m.source_id \
          AND rm.target_id = pm.recipient_id))",
    ),
    (
      "votes_and_bookmarks",
      "SELECT COUNT(*) AS count FROM discourse_import_mapping m \
       WHERE m.run_id = $1 AND m.entity_type IN ('like', 'bookmark') AND NOT ( \
         (m.entity_type = 'like' AND ( \
           (EXISTS (SELECT 1 FROM post p JOIN post_site ps ON ps.post_id = p.id \
             WHERE p.id = m.target_id AND p.origin_local_site_id = $2 AND ps.local_site_id = $2) \
            AND EXISTS (SELECT 1 FROM discourse_import_mapping va JOIN post_actions pa \
             ON pa.person_id = va.target_id AND pa.post_id = m.target_id \
             WHERE va.run_id = m.run_id AND va.entity_type = 'like_actor' \
               AND va.source_id = m.source_id AND pa.vote_is_upvote IS TRUE)) \
           OR (EXISTS (SELECT 1 FROM comment c JOIN comment_site cs ON cs.comment_id = c.id \
             WHERE c.id = m.target_id AND c.origin_local_site_id = $2 AND cs.local_site_id = $2) \
            AND EXISTS (SELECT 1 FROM discourse_import_mapping va JOIN comment_actions ca \
             ON ca.person_id = va.target_id AND ca.comment_id = m.target_id \
             WHERE va.run_id = m.run_id AND va.entity_type = 'like_actor' \
               AND va.source_id = m.source_id AND ca.vote_is_upvote IS TRUE)))) \
         OR (m.entity_type = 'bookmark' AND ( \
           (EXISTS (SELECT 1 FROM post p JOIN post_site ps ON ps.post_id = p.id \
             WHERE p.id = m.target_id AND p.origin_local_site_id = $2 AND ps.local_site_id = $2) \
            AND EXISTS (SELECT 1 FROM discourse_import_mapping ba JOIN post_actions pa \
             ON pa.person_id = ba.target_id AND pa.post_id = m.target_id \
             WHERE ba.run_id = m.run_id AND ba.entity_type = 'bookmark_actor' \
               AND ba.source_id = m.source_id AND pa.saved_at IS NOT NULL)) \
           OR (EXISTS (SELECT 1 FROM comment c JOIN comment_site cs ON cs.comment_id = c.id \
             WHERE c.id = m.target_id AND c.origin_local_site_id = $2 AND cs.local_site_id = $2) \
            AND EXISTS (SELECT 1 FROM discourse_import_mapping ba JOIN comment_actions ca \
             ON ca.person_id = ba.target_id AND ca.comment_id = m.target_id \
             WHERE ba.run_id = m.run_id AND ba.entity_type = 'bookmark_actor' \
               AND ba.source_id = m.source_id AND ca.saved_at IS NOT NULL)))))",
    ),
    (
      "tags",
      "SELECT COUNT(*) AS count FROM discourse_import_mapping m \
       WHERE m.run_id = $1 AND m.entity_type IN ('category_tag', 'topic_tag') \
       AND NOT EXISTS (SELECT 1 FROM community_tag ct JOIN community c ON c.id = ct.community_id \
         JOIN community_site cs ON cs.community_id = c.id \
         WHERE ct.id = m.target_id AND c.origin_local_site_id = $2 AND cs.local_site_id = $2)",
    ),
    (
      "uploads",
      "SELECT COUNT(*) AS count FROM discourse_import_mapping m \
       WHERE m.run_id = $1 AND m.entity_type = 'upload' AND NOT EXISTS ( \
         SELECT 1 FROM media_object mo JOIN media_reference mr ON mr.media_id = mo.id \
         WHERE mo.id = m.target_id AND mr.local_site_id = $2)",
    ),
    (
      "generic_file_uploads",
      "SELECT COUNT(*) AS count FROM discourse_import_mapping m \
       LEFT JOIN file_reference fr ON fr.id = m.target_id \
       LEFT JOIN file_object fo ON fo.id = fr.file_id \
       WHERE m.run_id = $1 AND m.entity_type = 'file_upload' AND \
       (fr.id IS NULL OR fr.local_site_id <> $2 OR fo.id IS NULL OR \
        NOT EXISTS (SELECT 1 FROM person_site ps WHERE ps.person_id = fr.owner_person_id \
          AND ps.local_site_id = $2))",
    ),
  ];
  for (name, query) in invalid_queries {
    let result = diesel::sql_query(query)
      .bind::<BigInt, _>(run.id)
      .bind::<Integer, _>(site_id.0)
      .get_result::<CountResult>(&mut get_conn(pool).await?)
      .await
      .with_context(|| format!("failed to validate target references for {name}"))?;
    invalid_target_reference_counts.insert(name.to_string(), result.count);
  }
  let stored_file_keys = diesel::sql_query(
    "SELECT DISTINCT fo.storage_key FROM discourse_import_mapping m \
     JOIN file_reference fr ON fr.id = m.target_id \
     JOIN file_object fo ON fo.id = fr.file_id \
     WHERE m.run_id = $1 AND m.entity_type = 'file_upload' ORDER BY fo.storage_key",
  )
  .bind::<BigInt, _>(run.id)
  .load::<StoredFileKey>(&mut get_conn(pool).await?)
  .await
  .context("failed to read imported generic file objects for storage validation")?;
  let mut invalid_file_object_count = 0_i64;
  let mut file_storage_validation_error = None;
  if !stored_file_keys.is_empty() {
    if let Some(config) = SETTINGS.s3() {
      let storage = build_s3_client(&config);
      for file in &stored_file_keys {
        match storage
          .head_object()
          .bucket(&config.bucket)
          .key(&file.storage_key)
          .send()
          .await
        {
          Ok(_) => {}
          Err(error)
            if error
              .raw_response()
              .is_some_and(|response| response.status().as_u16() == 404) =>
          {
            invalid_file_object_count += 1;
          }
          Err(error) => {
            invalid_file_object_count = stored_file_keys.len() as i64;
            file_storage_validation_error = Some(format!(
              "could not verify generic file storage object: {error}"
            ));
            break;
          }
        }
      }
    } else {
      invalid_file_object_count = stored_file_keys.len() as i64;
      file_storage_validation_error = Some(
        "generic file storage is not configured, so imported attachment objects cannot be verified"
          .to_string(),
      );
    }
  }
  invalid_target_reference_counts.insert(
    "generic_file_objects".to_string(),
    invalid_file_object_count,
  );
  invalid_target_reference_counts.insert(
    "discussion_relationships".to_string(),
    invalid_discussion_relationship_count,
  );
  invalid_target_reference_counts.insert(
    "category_memberships".to_string(),
    invalid_category_membership_count,
  );

  let comparisons = [
    ("users", "user"),
    ("community_categories", "category_community"),
    ("parent_categories", "category_multi_community"),
    ("public_topics", "topic"),
    ("public_topic_tags", "topic_tag"),
  ];
  let expected_likes = (source_counts["active_likes"] - interaction_skips.skipped_likes).max(0);
  let expected_bookmarks =
    (source_counts["supported_bookmarks"] - interaction_skips.skipped_bookmarks).max(0);
  let mut blocking_reasons = Vec::new();
  if invalid_discussion_relationship_count > 0 {
    blocking_reasons.push(format!(
      "{invalid_discussion_relationship_count} discussion posts or replies have invalid target relationships"
    ));
  }
  if let Some(error) = file_storage_validation_error {
    blocking_reasons.push(error);
  }
  #[derive(QueryableByName)]
  struct FailedImportPhase {
    #[diesel(sql_type = Text)]
    phase: String,
  }
  let failed_phases = diesel::sql_query(
    "SELECT phase FROM discourse_import_phase WHERE run_id = $1 AND status = 'failed' \
     AND phase <> 'validation' ORDER BY phase",
  )
  .bind::<BigInt, _>(run.id)
  .load::<FailedImportPhase>(&mut get_conn(pool).await?)
  .await
  .context("failed to inspect failed import phases")?;
  for failed_phase in failed_phases {
    blocking_reasons.push(format!(
      "import phase '{}' has a failed status",
      failed_phase.phase
    ));
  }
  for (source_name, mapped_name) in comparisons {
    let expected = source_counts.get(source_name).copied().unwrap_or_default();
    let actual = mapped_counts.get(mapped_name).copied().unwrap_or_default();
    if expected != actual {
      blocking_reasons.push(format!(
        "{source_name} count is {expected}, but {mapped_name} mappings contain {actual}"
      ));
    }
  }
  if expected_likes != mapped_counts["like"] {
    blocking_reasons.push(format!(
      "importable active likes count is {expected_likes}, but like mappings contain {}",
      mapped_counts["like"]
    ));
  }
  if expected_bookmarks != mapped_counts["bookmark"] {
    blocking_reasons.push(format!(
      "importable supported bookmarks count is {expected_bookmarks}, but bookmark mappings contain {}",
      mapped_counts["bookmark"]
    ));
  }
  let expected_upload_mappings = mapped_counts["upload"] + mapped_counts["file_upload"];
  if source_counts["upload_records"] != expected_upload_mappings {
    blocking_reasons.push(format!(
      "source upload count is {}, but image and attachment mappings contain {expected_upload_mappings}",
      source_counts["upload_records"]
    ));
  }
  let expected_private_message_copies =
    source_counts["private_message_copies"] + source_counts["chat_direct_message_copies"];
  if expected_private_message_copies != mapped_counts["private_message"] {
    blocking_reasons.push(format!(
      "private message copy count is {expected_private_message_copies}, but private_message mappings contain {}",
      mapped_counts["private_message"]
    ));
  }
  let expected_public_post_mappings = source_counts["public_posts"];
  let actual_public_post_mappings = mapped_counts["source_discussion_post"];
  if expected_public_post_mappings != actual_public_post_mappings {
    blocking_reasons.push(format!(
      "public_posts count is {expected_public_post_mappings}, but topic and reply mappings contain {actual_public_post_mappings}"
    ));
  }
  let phase_requirements = [
    ("users", "users"),
    ("categories", "categories_communities"),
    ("parent categories", "categories_multi_communities"),
    ("public discussions", "discussions"),
    ("private messages", "private_messages"),
    ("votes and bookmarks", "interactions"),
    ("topic tags", "tags"),
    ("image uploads", "media"),
  ];
  for (label, phase) in phase_requirements {
    let required_count = match phase {
      "users" => source_counts["users"],
      "categories_communities" => source_counts["categories"],
      "categories_multi_communities" => source_counts["parent_categories"],
      "discussions" => source_counts["public_posts"],
      "private_messages" => {
        source_counts["private_message_posts"] + source_counts["chat_direct_messages"]
      }
      "interactions" => expected_likes + expected_bookmarks,
      "tags" => source_counts["public_topic_tags"],
      "media" => source_counts["upload_records"],
      _ => 0,
    };
    if required_count > 0
      && !phase_completed(pool, run.id, phase)
        .await
        .map_err(convert_lemmy_error)?
    {
      blocking_reasons.push(format!(
        "required phase '{phase}' for {label} is not complete"
      ));
    }
  }
  for (kind, count) in &invalid_target_reference_counts {
    if *count > 0 {
      blocking_reasons.push(format!(
        "{count} {kind} mappings point to missing or wrong-site target records"
      ));
    }
  }
  let missing_community_mappings =
    source_counts["community_categories"] - mapped_counts["category_community"];
  if missing_community_mappings > 0 {
    blocking_reasons.push(format!(
      "{missing_community_mappings} source categories have no imported community mapping"
    ));
  }
  let expected_parent_mappings = source_counts["parent_categories"];
  let actual_parent_mappings = mapped_counts["category_multi_community"];
  if expected_parent_mappings != actual_parent_mappings {
    blocking_reasons.push(format!(
      "parent category count is {expected_parent_mappings}, but multi-community mappings contain {actual_parent_mappings}"
    ));
  }
  if (source_counts["upload_records"] > 0 || archived_upload_file_count > 0)
    && !phase_completed(pool, run.id, "media")
      .await
      .map_err(convert_lemmy_error)?
  {
    blocking_reasons.push(format!(
      "media phase is not complete: source has {} upload rows",
      source_counts["upload_records"]
    ));
  }
  let unresolved_protected_binding_count = diesel::sql_query(
    "SELECT COUNT(DISTINCT pmr.id) AS count FROM protected_media_reference pmr \
     LEFT JOIN file_reference fr ON fr.id = pmr.file_reference_id \
     LEFT JOIN media_reference mr ON mr.id = pmr.media_reference_id \
     WHERE pmr.local_site_id = $1 AND ((pmr.file_reference_id IS NOT NULL AND fr.id IS NULL) \
       OR (pmr.media_reference_id IS NOT NULL AND mr.id IS NULL) \
       OR (pmr.post_id IS NULL AND pmr.private_message_id IS NULL))",
  )
  .bind::<Integer, _>(site_id.0)
  .get_result::<CountResult>(&mut get_conn(pool).await?)
  .await
  .context("failed to validate protected media bindings")?
  .count;
  if unresolved_protected_binding_count > 0 {
    blocking_reasons.push(format!(
      "{unresolved_protected_binding_count} protected media bindings are invalid"
    ));
  }
  let unbound_protected_upload_count = diesel::sql_query(
    "SELECT COUNT(*) AS count FROM (SELECT DISTINCT ON (fr.id) fr.id, map.source_id::integer AS source_upload_id \
     FROM file_reference fr JOIN discourse_import_mapping map ON map.run_id = $1 \
       AND map.entity_type = 'file_upload' AND map.target_id = fr.id \
     WHERE fr.local_site_id = $2 AND NOT fr.is_public) candidates \
     WHERE NOT EXISTS (SELECT 1 FROM protected_media_reference pmr \
       WHERE pmr.file_reference_id = candidates.id)",
  )
  .bind::<BigInt, _>(run.id)
  .bind::<Integer, _>(site_id.0)
  .get_result::<CountResult>(&mut get_conn(pool).await?)
  .await
  .context("failed to validate protected file reference bindings")?.count;
  if unbound_protected_upload_count > 0 {
    blocking_reasons.push(format!(
      "{unbound_protected_upload_count} protected file references have no resource binding"
    ));
  }
  blocking_reasons.sort();
  blocking_reasons.dedup();
  let is_valid = blocking_reasons.is_empty();
  let report = ImportValidationReport {
    target_site_id: site_id.0,
    source_fingerprint_sha256: source_fingerprint.to_string(),
    source_counts,
    mapped_counts,
    archived_upload_file_count,
    invalid_target_reference_counts,
    blocking_reasons,
    import_run_status: if is_valid { "completed" } else { "failed" },
  };
  update_phase(
    pool,
    run.id,
    "validation",
    None,
    if is_valid { "completed" } else { "failed" },
    0,
  )
  .await
  .map_err(convert_lemmy_error)?;
  store_run_report(pool, run.id, &serde_json::json!({"validation": report}))
    .await
    .map_err(convert_lemmy_error)?;
  set_run_status(pool, run.id, if is_valid { "completed" } else { "failed" })
    .await
    .map_err(convert_lemmy_error)?;
  Ok(report)
}

#[derive(QueryableByName)]
struct SourceUpload {
  #[diesel(sql_type = Integer)]
  id: i32,
  #[diesel(sql_type = Integer)]
  user_id: i32,
  #[diesel(sql_type = Text)]
  original_filename: String,
  #[diesel(sql_type = BigInt)]
  filesize: i64,
  #[diesel(sql_type = Text)]
  url: String,
  #[diesel(sql_type = Nullable<Text>)]
  sha1: Option<String>,
  #[diesel(sql_type = Nullable<Text>)]
  extension: Option<String>,
  #[diesel(sql_type = Bool)]
  secure: bool,
  #[diesel(sql_type = Nullable<BigInt>)]
  access_control_post_id: Option<i64>,
}

#[derive(QueryableByName)]
struct SourceUploadVariant {
  #[diesel(sql_type = Integer)]
  upload_id: i32,
  #[diesel(sql_type = Text)]
  url: String,
}

#[derive(QueryableByName)]
struct SourceUploadId {
  #[diesel(sql_type = Integer)]
  upload_id: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SourceProtectedTarget {
  Post(i32),
  PrivatePost(i32),
  ChatMessage(i64, i64),
}

#[derive(QueryableByName)]
struct SourceUploadTarget {
  #[diesel(sql_type = Integer)]
  upload_id: i32,
  #[diesel(sql_type = Text)]
  target_type: String,
  #[diesel(sql_type = BigInt)]
  target_id: i64,
  #[diesel(sql_type = Nullable<BigInt>)]
  channel_id: Option<i64>,
}

#[derive(QueryableByName)]
struct TargetMessageMapping {
  #[diesel(sql_type = BigInt)]
  target_id: i64,
}

#[derive(QueryableByName)]
struct SourcePostTopic {
  #[diesel(sql_type = Integer)]
  topic_id: i32,
}

#[derive(QueryableByName)]
struct SourcePostTarget {
  #[diesel(sql_type = Text)]
  archetype: String,
  #[diesel(sql_type = Integer)]
  id: i32,
}

#[derive(QueryableByName)]
struct SourceAvatar {
  #[diesel(sql_type = Integer)]
  user_id: i32,
  #[diesel(sql_type = Integer)]
  uploaded_avatar_id: i32,
}

#[derive(QueryableByName)]
struct SourceCategoryImages {
  #[diesel(sql_type = Integer)]
  category_id: i32,
  #[diesel(sql_type = Nullable<Integer>)]
  uploaded_logo_id: Option<i32>,
  #[diesel(sql_type = Nullable<Integer>)]
  uploaded_background_id: Option<i32>,
}

#[derive(serde::Deserialize)]
struct PictrsUploadResponse {
  msg: String,
  #[serde(default)]
  files: Vec<PictrsUploadFile>,
}

#[derive(serde::Deserialize)]
struct PictrsUploadFile {
  file: String,
  details: PictrsUploadDetails,
}

#[derive(serde::Deserialize)]
struct PictrsUploadDetails {
  width: u16,
  height: u16,
  content_type: String,
  blurhash: Option<String>,
}

struct ImportedMediaItem {
  source_upload_id: i32,
  media_id: Option<i64>,
  file_reference_id: Option<i32>,
  media_reference_id: Option<i64>,
  is_protected: bool,
  target_url: String,
  replacements: Vec<String>,
}

#[derive(QueryableByName)]
struct TargetFileReference {
  #[diesel(sql_type = Integer)]
  id: i32,
  #[diesel(sql_type = Text)]
  public_id: String,
  #[diesel(sql_type = Text)]
  content_hash: String,
}

#[derive(QueryableByName)]
struct TargetMediaObject {
  #[diesel(sql_type = BigInt)]
  id: i64,
  #[diesel(sql_type = Text)]
  canonical_pictrs_alias: String,
}

#[derive(QueryableByName)]
struct SourceMediaPost {
  #[diesel(sql_type = Integer)]
  id: i32,
  #[diesel(sql_type = Integer)]
  topic_id: i32,
  #[diesel(sql_type = Integer)]
  post_number: i32,
  #[diesel(sql_type = Text)]
  raw: String,
}

#[derive(QueryableByName)]
struct SourcePrivatePostRaw {
  #[diesel(sql_type = Integer)]
  id: i32,
  #[diesel(sql_type = Text)]
  raw: String,
}

#[derive(QueryableByName)]
struct SourceChatRaw {
  #[diesel(sql_type = BigInt)]
  id: i64,
  #[diesel(sql_type = BigInt)]
  channel_id: i64,
  #[diesel(sql_type = Text)]
  raw: String,
}

#[derive(QueryableByName)]
struct TargetMediaContent {
  #[diesel(sql_type = Nullable<Text>)]
  content: Option<String>,
}

#[derive(QueryableByName)]
struct SourceTargetMediaContent {
  #[diesel(sql_type = Text)]
  source_id: String,
  #[diesel(sql_type = BigInt)]
  target_id: i64,
  #[diesel(sql_type = Nullable<Text>)]
  content: Option<String>,
}

async fn ensure_protected_media_reference(
  pool: &mut DbPool<'_>,
  site_id: LocalSiteId,
  media_id: i64,
) -> Result<i64> {
  MediaReference::ensure(
    pool,
    &MediaReferenceInsertForm {
      local_site_id: site_id,
      media_id,
      owner_person_id: None,
      post_id: None,
      purpose: "protected".to_string(),
    },
  )
  .await
  .map_err(convert_lemmy_error)?;
  let references = MediaReference::list_for_site_and_media(pool, site_id, media_id)
    .await
    .map_err(convert_lemmy_error)?;
  references
    .into_iter()
    .find(|reference| {
      reference.owner_person_id.is_none()
        && reference.post_id.is_none()
        && reference.purpose == "protected"
    })
    .map(|reference| reference.id)
    .ok_or_else(|| anyhow!("protected media reference was not created"))
}

async fn load_protected_upload_targets(
  source: &mut AsyncPgConnection,
) -> Result<HashMap<i32, Vec<SourceProtectedTarget>>> {
  let targets = diesel::sql_query(
    "SELECT ur.upload_id::integer AS upload_id, ur.target_type, ur.target_id, \
       CASE WHEN ur.target_type = 'ChatMessage' THEN m.chat_channel_id::bigint ELSE NULL END AS channel_id \
     FROM upload_references ur LEFT JOIN chat_messages m \
       ON ur.target_type = 'ChatMessage' AND m.id = ur.target_id \
     WHERE ur.target_type IN ('Post', 'ChatMessage') \
       AND (ur.target_type = 'ChatMessage' OR EXISTS ( \
         SELECT 1 FROM posts p JOIN topics t ON t.id = p.topic_id \
         WHERE p.id = ur.target_id AND (t.archetype = 'private_message' \
           OR t.deleted_at IS NULL OR EXISTS (SELECT 1 FROM categories c WHERE c.id = t.category_id)))) \
     ORDER BY ur.upload_id, ur.target_id",
  )
  .load::<SourceUploadTarget>(source)
  .await
  .context("failed to read source upload-to-message references")?;
  let mut result = HashMap::<i32, Vec<SourceProtectedTarget>>::new();
  for target in targets {
    let upload_id = target.upload_id;
    let target = match target.target_type.as_str() {
      "Post" => {
        let post = diesel::sql_query(
          "SELECT t.archetype, p.id FROM posts p JOIN topics t ON t.id = p.topic_id WHERE p.id = $1",
        )
        .bind::<BigInt, _>(target.target_id)
        .get_result::<SourcePostTarget>(source)
        .await
        .optional()
        .context("failed to resolve uploaded post reference")?;
        if let Some(post) = post {
          if post.archetype == "private_message" {
            Some(SourceProtectedTarget::PrivatePost(post.id))
          } else {
            Some(SourceProtectedTarget::Post(post.id))
          }
        } else {
          None
        }
      }
      "ChatMessage" => target
        .channel_id
        .map(|channel_id| SourceProtectedTarget::ChatMessage(target.target_id, channel_id)),
      _ => None,
    };
    if let Some(target) = target {
      result.entry(upload_id).or_default().push(target);
    }
  }
  Ok(result)
}

fn imported_pm_person_id(
  user_mappings: &HashMap<String, i64>,
  source_user_id: Option<i32>,
  system_account_id: i32,
) -> Option<i64> {
  match source_user_id {
    None | Some(-1 | -2) => Some(i64::from(system_account_id)),
    Some(source_user_id) if source_user_id > 0 => {
      user_mappings.get(&source_user_id.to_string()).copied()
    }
    Some(_) => Some(i64::from(system_account_id)),
  }
}

fn private_message_recipient_source_ids(author_id: Option<i32>, participants: &[i32]) -> Vec<i32> {
  let recipients = participants
    .iter()
    .copied()
    .filter(|user_id| Some(*user_id) != author_id)
    .collect::<Vec<_>>();
  if !recipients.is_empty() {
    return recipients;
  }

  // An unknown author leaves every recorded participant as a valid recipient.
  // Sender-only or empty rosters fall back to the sender, or the system user.
  if author_id.is_none() && !participants.is_empty() {
    participants.to_vec()
  } else {
    vec![author_id.unwrap_or(-1)]
  }
}

async fn load_private_message_upload_ids(source: &mut AsyncPgConnection) -> Result<HashSet<i32>> {
  let ids = diesel::sql_query(
    "SELECT DISTINCT ur.upload_id::integer AS upload_id FROM upload_references ur \
     JOIN posts p ON ur.target_type = 'Post' AND p.id = ur.target_id \
     JOIN topics t ON t.id = p.topic_id WHERE t.archetype = 'private_message'",
  )
  .load::<SourceUploadId>(source)
  .await
  .context("failed to read private-message upload references")?;
  Ok(ids.into_iter().map(|row| row.upload_id).collect())
}

async fn load_public_post_upload_ids(source: &mut AsyncPgConnection) -> Result<HashSet<i32>> {
  let ids = diesel::sql_query(
    "SELECT DISTINCT ur.upload_id::integer AS upload_id FROM upload_references ur \
     JOIN posts p ON ur.target_type = 'Post' AND p.id = ur.target_id \
     JOIN topics t ON t.id = p.topic_id WHERE t.archetype <> 'private_message'",
  )
  .load::<SourceUploadId>(source)
  .await
  .context("failed to read public-post upload references")?;
  Ok(ids.into_iter().map(|row| row.upload_id).collect())
}

async fn load_chat_upload_ids(source: &mut AsyncPgConnection) -> Result<HashSet<i32>> {
  let chat_tables = diesel::sql_query(
    "SELECT to_regclass('public.chat_messages') IS NOT NULL AS has_messages, \
     to_regclass('public.chat_channels') IS NOT NULL AS has_channels, \
     to_regclass('public.direct_message_channels') IS NOT NULL AS has_dm_channels, \
     to_regclass('public.direct_message_users') IS NOT NULL AS has_dm_users",
  )
  .get_result::<SourceChatTables>(source)
  .await?;
  if !(chat_tables.has_messages
    && chat_tables.has_channels
    && chat_tables.has_dm_channels
    && chat_tables.has_dm_users)
  {
    return Ok(HashSet::new());
  }
  let ids = diesel::sql_query(
    "SELECT DISTINCT ur.upload_id::integer AS upload_id FROM upload_references ur WHERE ur.target_type = 'ChatMessage'",
  )
  .load::<SourceUploadId>(source)
  .await
  .context("failed to read Chat upload references")?;
  Ok(ids.into_iter().map(|row| row.upload_id).collect())
}

async fn load_private_message_copies(
  pool: &mut DbPool<'_>,
  run_id: i64,
  source_post_id: i32,
) -> Result<Vec<TargetMessageMapping>> {
  diesel::sql_query(
    "SELECT target_id FROM discourse_import_mapping WHERE run_id = $1 \
     AND entity_type = 'private_message' AND source_id ~ $2 ORDER BY target_id",
  )
  .bind::<BigInt, _>(run_id)
  .bind::<Text, _>(format!("^[0-9]+:{source_post_id}:-?[0-9]+$"))
  .load::<TargetMessageMapping>(&mut get_conn(pool).await?)
  .await
  .context("failed to resolve imported private-message copies")
}

async fn load_chat_message_copies(
  pool: &mut DbPool<'_>,
  run_id: i64,
  source_message_id: i64,
  channel_id: i64,
) -> Result<Vec<TargetMessageMapping>> {
  diesel::sql_query(
    "SELECT target_id FROM discourse_import_mapping WHERE run_id = $1 \
     AND entity_type = 'private_message' AND source_id ~ $2 ORDER BY target_id",
  )
  .bind::<BigInt, _>(run_id)
  .bind::<Text, _>(format!("^0:{source_message_id}:{channel_id}:-?[0-9]+$"))
  .load::<TargetMessageMapping>(&mut get_conn(pool).await?)
  .await
  .context("failed to resolve imported Chat message copies")
}

async fn load_source_protected_scopes(
  source: &mut AsyncPgConnection,
  upload_id: i32,
) -> Result<Vec<SourceProtectedTarget>> {
  let scopes = diesel::sql_query(
    "SELECT ur.upload_id::integer AS upload_id, ur.target_type, ur.target_id, \
       CASE WHEN ur.target_type = 'ChatMessage' THEN m.chat_channel_id::bigint ELSE NULL END AS channel_id \
     FROM upload_references ur LEFT JOIN chat_messages m \
       ON ur.target_type = 'ChatMessage' AND m.id = ur.target_id \
     WHERE ur.upload_id = $1 AND ur.target_type IN ('Post', 'ChatMessage') ORDER BY ur.target_id",
  )
  .bind::<Integer, _>(upload_id)
  .load::<SourceUploadTarget>(source)
  .await
  .context("failed to resolve protected source upload targets")?;
  let mut result = Vec::new();
  for scope in scopes {
    let resolved = match scope.target_type.as_str() {
      "Post" => {
        let post = diesel::sql_query(
          "SELECT t.archetype, p.id FROM posts p JOIN topics t ON t.id = p.topic_id WHERE p.id = $1",
        )
        .bind::<BigInt, _>(scope.target_id)
        .get_result::<SourcePostTarget>(source)
        .await
        .optional()?;
        post.map(|post| {
          if post.archetype == "private_message" {
            SourceProtectedTarget::PrivatePost(post.id)
          } else {
            SourceProtectedTarget::Post(post.id)
          }
        })
      }
      "ChatMessage" => scope
        .channel_id
        .map(|channel_id| SourceProtectedTarget::ChatMessage(scope.target_id, channel_id)),
      _ => None,
    };
    if let Some(resolved) = resolved {
      result.push(resolved);
    }
  }
  Ok(result)
}

async fn bind_imported_media_scope(
  source: &mut AsyncPgConnection,
  pool: &mut DbPool<'_>,
  site_id: LocalSiteId,
  run_id: i64,
  scope: SourceProtectedTarget,
  file_reference_id: Option<i32>,
  media_id: Option<i64>,
) -> Result<()> {
  let media_reference_id = match media_id {
    Some(media_id) => Some(ensure_protected_media_reference(pool, site_id, media_id).await?),
    None => None,
  };
  match scope {
    SourceProtectedTarget::Post(source_post_id) => {
      let Some(_) = read_mapping(
        pool,
        run_id,
        "source_discussion_post",
        &source_post_id.to_string(),
      )
      .await
      .map_err(convert_lemmy_error)?
      else {
        return Ok(());
      };
      let source_post = diesel::sql_query("SELECT topic_id FROM posts WHERE id = $1")
        .bind::<Integer, _>(source_post_id)
        .get_result::<SourcePostTopic>(source)
        .await?;
      let Some(root_id) = read_mapping(pool, run_id, "topic", &source_post.topic_id.to_string())
        .await
        .map_err(convert_lemmy_error)?
      else {
        return Ok(());
      };
      ensure_protected_media_binding(
        pool,
        site_id,
        file_reference_id,
        media_reference_id,
        Some(PostId(root_id as i32)),
        None,
      )
      .await?;
    }
    SourceProtectedTarget::PrivatePost(source_post_id) => {
      for copy in load_private_message_copies(pool, run_id, source_post_id).await? {
        ensure_protected_media_binding(
          pool,
          site_id,
          file_reference_id,
          media_reference_id,
          None,
          Some(PrivateMessageId(copy.target_id as i32)),
        )
        .await?;
      }
    }
    SourceProtectedTarget::ChatMessage(source_message_id, channel_id) => {
      for copy in load_chat_message_copies(pool, run_id, source_message_id, channel_id).await? {
        ensure_protected_media_binding(
          pool,
          site_id,
          file_reference_id,
          media_reference_id,
          None,
          Some(PrivateMessageId(copy.target_id as i32)),
        )
        .await?;
      }
    }
  }
  Ok(())
}

async fn ensure_protected_media_binding(
  pool: &mut DbPool<'_>,
  site_id: LocalSiteId,
  file_reference_id: Option<i32>,
  media_reference_id: Option<i64>,
  post_id: Option<PostId>,
  private_message_id: Option<PrivateMessageId>,
) -> Result<()> {
  if file_reference_id.is_none() && media_reference_id.is_none() {
    return Ok(());
  }
  ProtectedMediaReference::ensure(
    pool,
    &ProtectedMediaReferenceInsertForm {
      local_site_id: site_id,
      file_reference_id,
      media_reference_id,
      post_id,
      private_message_id,
    },
  )
  .await
  .map_err(convert_lemmy_error)?;
  Ok(())
}

async fn read_imported_private_message_content(
  pool: &mut DbPool<'_>,
  message_id: i32,
) -> Result<String> {
  diesel::sql_query("SELECT content FROM private_message WHERE id = $1")
    .bind::<Integer, _>(message_id)
    .get_result::<TargetMediaContent>(&mut get_conn(pool).await?)
    .await
    .context("failed to read imported private message for media rewrite")
    .map(|row| row.content.unwrap_or_default())
}

async fn update_imported_private_message_content(
  pool: &mut DbPool<'_>,
  message_id: i32,
  content: &str,
) -> Result<()> {
  diesel::sql_query("UPDATE private_message SET content = $1 WHERE id = $2")
    .bind::<Text, _>(content)
    .bind::<Integer, _>(message_id)
    .execute(&mut get_conn(pool).await?)
    .await
    .context("failed to rewrite imported private-message media URL")?;
  Ok(())
}

fn replace_media_tokens(content: &mut String, item: &ImportedMediaItem) {
  for token in &item.replacements {
    if !token.is_empty() {
      *content = content.replace(token, &item.target_url);
    }
  }
}

async fn rewrite_imported_media_references(
  source: &mut AsyncPgConnection,
  pool: &mut DbPool<'_>,
  run_id: i64,
  site_id: LocalSiteId,
  media_items: &[ImportedMediaItem],
  all_source_tokens: &[String],
  report: &mut MediaImportReport,
) -> Result<()> {
  let source_posts = diesel::sql_query(
    "SELECT p.id, p.topic_id, p.post_number, COALESCE(p.raw, '') AS raw \
     FROM posts p JOIN topics t ON t.id = p.topic_id \
     WHERE t.archetype <> 'private_message' AND (p.post_type IN (1, 2) OR p.post_number = 1) \
       AND (t.deleted_at IS NULL OR EXISTS (SELECT 1 FROM categories c WHERE c.id = t.category_id)) \
     ORDER BY p.topic_id, p.post_number",
  )
  .load::<SourceMediaPost>(source)
  .await
  .context("failed to read Discourse source posts for media URL rewriting")?;
  let topic_mappings = load_import_mapping_cache(pool, run_id, "topic").await?;
  let mut rewritten_posts = Vec::<(i32, String)>::new();
  let mut rewritten_comments = Vec::<(i32, String)>::new();
  let candidates = source_posts
    .into_iter()
    .filter(|post| {
      all_source_tokens
        .iter()
        .any(|token| !token.is_empty() && post.raw.contains(token))
    })
    .collect::<Vec<_>>();
  let root_source_ids = candidates
    .iter()
    .filter(|post| post.post_number == 1)
    .map(|post| post.id.to_string())
    .collect::<Vec<_>>();
  let reply_source_ids = candidates
    .iter()
    .filter(|post| post.post_number != 1)
    .map(|post| post.id.to_string())
    .collect::<Vec<_>>();
  let mut target_contents = HashMap::<i32, (i64, Option<String>)>::new();
  if !root_source_ids.is_empty() || !reply_source_ids.is_empty() {
    let contents = diesel::sql_query(
      "SELECT m.source_id, m.target_id, p.body AS content FROM discourse_import_mapping m \
       JOIN post p ON p.id = m.target_id \
       WHERE m.run_id = $1 AND m.entity_type = 'source_discussion_post' \
         AND m.source_id = ANY($2) \
       UNION ALL \
       SELECT m.source_id, m.target_id, c.content FROM discourse_import_mapping m \
       JOIN comment c ON c.id = m.target_id \
       WHERE m.run_id = $1 AND m.entity_type = 'source_discussion_post' \
         AND m.source_id = ANY($3)",
    )
    .bind::<BigInt, _>(run_id)
    .bind::<Array<Text>, _>(&root_source_ids)
    .bind::<Array<Text>, _>(&reply_source_ids)
    .load::<SourceTargetMediaContent>(&mut get_conn(pool).await?)
    .await
    .context("failed to batch-read imported content for media rewriting")?;
    for content in contents {
      if let Ok(source_id) = content.source_id.parse::<i32>() {
        target_contents.insert(source_id, (content.target_id, content.content));
      }
    }
  }
  for source_post in candidates {
    /* Most posts contain no upload URL, so target content is loaded only for matches. */
    if !all_source_tokens
      .iter()
      .any(|token| !token.is_empty() && source_post.raw.contains(token))
    {
      continue;
    }
    let content_value = target_contents.remove(&source_post.id);
    let Some((target_id, content_value)) = content_value else {
      continue;
    };
    let Some(mut content_value) = content_value else {
      continue;
    };
    let root_post_id = topic_mappings
      .get(&source_post.topic_id.to_string())
      .copied()
      .context("imported reply has no mapped topic starter")?;
    let is_topic = source_post.post_number == 1;
    let mut changed = false;
    let candidate_items = media_items
      .iter()
      .filter(|item| {
        item
          .replacements
          .iter()
          .any(|replacement| !replacement.is_empty() && source_post.raw.contains(replacement))
      })
      .collect::<Vec<_>>();
    for item in candidate_items {
      let matched = item
        .replacements
        .iter()
        .any(|replacement| !replacement.is_empty() && content_value.contains(replacement));
      if !matched {
        continue;
      }
      for replacement in &item.replacements {
        if !replacement.is_empty() && content_value.contains(replacement) {
          content_value = content_value.replace(replacement, &item.target_url);
          changed = true;
        }
      }
      if item.is_protected {
        let target_post_id = PostId(root_post_id as i32);
        let media_reference_id = if let Some(reference_id) = item.media_reference_id {
          Some(reference_id)
        } else if let Some(media_id) = item.media_id {
          Some(ensure_protected_media_reference(pool, site_id, media_id).await?)
        } else {
          None
        };
        ensure_protected_media_binding(
          pool,
          site_id,
          item.file_reference_id,
          media_reference_id,
          Some(target_post_id),
          None,
        )
        .await?;
        if item.media_id.is_some() {
          report.rewritten_media_reference_count += 1;
        }
      } else if let Some(media_id) = item.media_id {
        MediaReference::ensure(
          pool,
          &MediaReferenceInsertForm {
            local_site_id: site_id,
            media_id,
            owner_person_id: None,
            post_id: Some(PostId(root_post_id as i32)),
            purpose: "post".to_string(),
          },
        )
        .await
        .map_err(convert_lemmy_error)?;
        report.rewritten_media_reference_count += 1;
      }
    }
    if all_source_tokens
      .iter()
      .any(|token| !token.is_empty() && content_value.contains(token))
    {
      report
        .unresolved_content_source_post_ids
        .push(source_post.id);
    }
    if changed {
      if is_topic {
        rewritten_posts.push((target_id as i32, content_value));
      } else {
        rewritten_comments.push((target_id as i32, content_value));
      }
      report.rewritten_source_post_count += 1;
    }
  }
  if !rewritten_posts.is_empty() {
    let (ids, contents): (Vec<_>, Vec<_>) = rewritten_posts.into_iter().unzip();
    diesel::sql_query(
      "UPDATE post AS p SET body = batch.content FROM \
       UNNEST($1::integer[], $2::text[]) AS batch(id, content) WHERE p.id = batch.id",
    )
    .bind::<Array<Integer>, _>(&ids)
    .bind::<Array<Text>, _>(&contents)
    .execute(&mut get_conn(pool).await?)
    .await
    .context("failed to batch-update imported topic media URLs")?;
  }
  if !rewritten_comments.is_empty() {
    let (ids, contents): (Vec<_>, Vec<_>) = rewritten_comments.into_iter().unzip();
    diesel::sql_query(
      "UPDATE comment AS c SET content = batch.content FROM \
       UNNEST($1::integer[], $2::text[]) AS batch(id, content) WHERE c.id = batch.id",
    )
    .bind::<Array<Integer>, _>(&ids)
    .bind::<Array<Text>, _>(&contents)
    .execute(&mut get_conn(pool).await?)
    .await
    .context("failed to batch-update imported reply media URLs")?;
  }
  for item in media_items {
    if item.is_protected {
      let scopes = load_source_protected_scopes(source, item.source_upload_id).await?;
      let mut bound_any = false;
      for scope in scopes {
        match scope {
          SourceProtectedTarget::Post(source_post_id) => {
            if read_mapping(
              pool,
              run_id,
              "source_discussion_post",
              &source_post_id.to_string(),
            )
            .await
            .map_err(convert_lemmy_error)?
            .is_none()
            {
              report
                .unresolved_protected_upload_ids
                .push(item.source_upload_id);
              continue;
            };
            let source_post = diesel::sql_query("SELECT topic_id FROM posts WHERE id = $1")
              .bind::<Integer, _>(source_post_id)
              .get_result::<SourcePostTopic>(source)
              .await?;
            let root_id = read_mapping(pool, run_id, "topic", &source_post.topic_id.to_string())
              .await
              .map_err(convert_lemmy_error)?;
            let Some(root_id) = root_id else {
              report
                .unresolved_protected_upload_ids
                .push(item.source_upload_id);
              continue;
            };
            let media_reference_id = match (item.media_reference_id, item.media_id) {
              (Some(id), _) => Some(id),
              (None, Some(media_id)) => {
                Some(ensure_protected_media_reference(pool, site_id, media_id).await?)
              }
              _ => None,
            };
            ensure_protected_media_binding(
              pool,
              site_id,
              item.file_reference_id,
              media_reference_id,
              Some(PostId(root_id as i32)),
              None,
            )
            .await?;
            bound_any = true;
          }
          SourceProtectedTarget::PrivatePost(source_post_id) => {
            let copies = load_private_message_copies(pool, run_id, source_post_id).await?;
            let mut bound = false;
            for copy in copies {
              let media_reference_id = match (item.media_reference_id, item.media_id) {
                (Some(id), _) => Some(id),
                (None, Some(media_id)) => {
                  Some(ensure_protected_media_reference(pool, site_id, media_id).await?)
                }
                _ => None,
              };
              ensure_protected_media_binding(
                pool,
                site_id,
                item.file_reference_id,
                media_reference_id,
                None,
                Some(PrivateMessageId(copy.target_id as i32)),
              )
              .await?;
              bound_any = true;
              bound = true;
            }
            if !bound {
              report
                .unresolved_protected_upload_ids
                .push(item.source_upload_id);
            }
          }
          SourceProtectedTarget::ChatMessage(source_chat_id, channel_id) => {
            let copies = load_chat_message_copies(pool, run_id, source_chat_id, channel_id).await?;
            let mut bound = false;
            for copy in copies {
              let media_reference_id = match (item.media_reference_id, item.media_id) {
                (Some(id), _) => Some(id),
                (None, Some(media_id)) => {
                  Some(ensure_protected_media_reference(pool, site_id, media_id).await?)
                }
                _ => None,
              };
              ensure_protected_media_binding(
                pool,
                site_id,
                item.file_reference_id,
                media_reference_id,
                None,
                Some(PrivateMessageId(copy.target_id as i32)),
              )
              .await?;
              bound_any = true;
              bound = true;
            }
            if !bound {
              report
                .unresolved_protected_upload_ids
                .push(item.source_upload_id);
            }
          }
        }
      }
      if !bound_any {
        report
          .unresolved_protected_upload_ids
          .push(item.source_upload_id);
      }
    }
  }
  let private_posts = diesel::sql_query(
    "SELECT p.id, COALESCE(p.raw, '') AS raw FROM posts p JOIN topics t ON t.id = p.topic_id \
     WHERE t.archetype = 'private_message' AND p.post_type = 1",
  )
  .load::<SourcePrivatePostRaw>(source)
  .await
  .context("failed to scan private messages for media references")?;
  let chat_messages = diesel::sql_query(
    "SELECT m.id, dmc.id AS channel_id, COALESCE(m.message, m.cooked, '') AS raw FROM chat_messages m \
     JOIN chat_channels cc ON cc.id = m.chat_channel_id AND cc.chatable_type = 'DirectMessage' \
     JOIN direct_message_channels dmc ON dmc.id = cc.chatable_id",
  )
  .load::<SourceChatRaw>(source)
  .await
  .context("failed to scan Chat messages for media references")?;
  for chat_message in chat_messages {
    let matching_items = media_items
      .iter()
      .filter(|item| {
        item.is_protected
          && item
            .replacements
            .iter()
            .any(|token| !token.is_empty() && chat_message.raw.contains(token))
      })
      .collect::<Vec<_>>();
    let contains_any_token = all_source_tokens
      .iter()
      .any(|token| !token.is_empty() && chat_message.raw.contains(token));
    if matching_items.is_empty() && !contains_any_token {
      continue;
    }
    let copies =
      load_chat_message_copies(pool, run_id, chat_message.id, chat_message.channel_id).await?;
    for copy in &copies {
      let mut content = read_imported_private_message_content(pool, copy.target_id as i32).await?;
      let original = content.clone();
      for item in &matching_items {
        replace_media_tokens(&mut content, item);
      }
      if content != original {
        update_imported_private_message_content(pool, copy.target_id as i32, &content).await?;
      }
    }
    if contains_any_token && copies.is_empty() {
      report
        .unresolved_protected_upload_ids
        .extend(matching_items.iter().map(|item| item.source_upload_id));
    }
  }
  for private_post in private_posts {
    let matching_items = media_items
      .iter()
      .filter(|item| {
        item.is_protected
          && item
            .replacements
            .iter()
            .any(|token| !token.is_empty() && private_post.raw.contains(token))
      })
      .collect::<Vec<_>>();
    let contains_any_token = all_source_tokens
      .iter()
      .any(|token| !token.is_empty() && private_post.raw.contains(token));
    if matching_items.is_empty() && !contains_any_token {
      continue;
    }
    let copies = load_private_message_copies(pool, run_id, private_post.id).await?;
    for copy in &copies {
      let mut content = read_imported_private_message_content(pool, copy.target_id as i32).await?;
      let original = content.clone();
      for item in &matching_items {
        replace_media_tokens(&mut content, item);
      }
      if content != original {
        update_imported_private_message_content(pool, copy.target_id as i32, &content).await?;
      }
    }
    if contains_any_token && copies.is_empty() {
      report
        .unresolved_private_message_source_post_ids
        .push(private_post.id);
    }
  }
  Ok(())
}

fn upload_source_reference_tokens(upload: &SourceUpload) -> Vec<String> {
  let mut tokens = vec![upload.url.clone()];
  if let Some(path) = upload_url_path(&upload.url) {
    tokens.push(path);
  }
  if let Some(sha1) = upload_source_sha1(upload)
    && let Ok(base62) = base62_sha1(&sha1)
  {
    let extension = upload
      .extension
      .as_deref()
      .or_else(|| {
        Path::new(&upload.original_filename)
          .extension()
          .and_then(|e| e.to_str())
      })
      .unwrap_or_default()
      .trim_start_matches('.');
    let suffix = if extension.is_empty() {
      String::new()
    } else {
      format!(".{extension}")
    };
    tokens.extend([
      format!("upload://{base62}{suffix}"),
      format!("upload://{base62}"),
      format!("/uploads/short-url/{base62}{suffix}"),
      format!("/uploads/short-url/{base62}"),
    ]);
  }
  tokens.sort_by(|left, right| right.len().cmp(&left.len()).then(left.cmp(right)));
  tokens.dedup();
  tokens
}

fn upload_source_sha1(upload: &SourceUpload) -> Option<String> {
  let valid_sha1 = |value: &str| {
    (value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
      .then(|| value.to_ascii_lowercase())
  };
  upload.sha1.as_deref().and_then(valid_sha1).or_else(|| {
    let path = upload_url_path(&upload.url)?;
    let file_stem = Path::new(&path).file_stem()?.to_str()?;
    valid_sha1(file_stem)
  })
}

fn safe_import_filename(filename: &str) -> String {
  let filename = filename.replace(['/', '\\'], "_");
  let filename = Path::new(&filename)
    .file_name()
    .and_then(|value| value.to_str())
    .unwrap_or("attachment");
  let safe = filename
    .chars()
    .filter(|character| !character.is_control())
    .collect::<String>();
  if safe.trim().is_empty() {
    "attachment".to_string()
  } else {
    safe
  }
}

fn build_s3_client(config: &lemmy_utils::settings::structs::ResolvedS3Config) -> S3Client {
  let sdk_config = aws_sdk_s3::Config::builder()
    .behavior_version_latest()
    .endpoint_url(config.endpoint.clone())
    .region(Region::new(config.region.clone()))
    .credentials_provider(Credentials::new(
      config.access_key.clone(),
      config.secret_key.clone(),
      None,
      None,
      "lemmy-discourse-import",
    ))
    .force_path_style(config.use_path_style)
    .build();
  S3Client::from_conf(sdk_config)
}

async fn ensure_generic_file_object(
  pool: &mut DbPool<'_>,
  storage: &S3Client,
  bucket: &str,
  bytes: Vec<u8>,
  size_bytes: i64,
  content_type: &str,
) -> Result<FileObject> {
  let content_hash = hex::encode(<Sha256 as Sha2Digest>::digest(&bytes));
  let storage_key = format!("files/{content_hash}");
  let object_registered = FileObject::read_by_hash(pool, &content_hash)
    .await
    .map_err(convert_lemmy_error)?
    .is_some();
  let object_present = if object_registered {
    match storage
      .head_object()
      .bucket(bucket)
      .key(&storage_key)
      .send()
      .await
    {
      Ok(_) => true,
      Err(error)
        if error
          .raw_response()
          .is_some_and(|response| response.status().as_u16() == 404) =>
      {
        false
      }
      Err(error) => return Err(anyhow!("could not check generic file in S3: {error}")),
    }
  } else {
    false
  };
  if !object_present {
    storage
      .put_object()
      .bucket(bucket)
      .key(&storage_key)
      .content_type(content_type)
      .body(ByteStream::from(bytes))
      .send()
      .await
      .context("failed to store imported generic attachment")?;
  }
  let (object, _) = FileObject::create_or_read(
    pool,
    &FileObjectInsertForm {
      content_hash,
      storage_key,
      size_bytes,
      content_type: content_type.to_string(),
    },
  )
  .await
  .map_err(convert_lemmy_error)?;
  Ok(object)
}

struct ArchiveUploadIndex {
  exact_paths: HashMap<String, String>,
  original_suffixes: HashMap<String, Option<String>>,
}

impl ArchiveUploadIndex {
  fn new(members: &[String]) -> Self {
    let mut exact_paths = HashMap::new();
    let mut original_suffixes = HashMap::new();
    for member in members
      .iter()
      .filter(|member| member.starts_with("uploads/") && !member.ends_with('/'))
    {
      exact_paths.insert(member.clone(), member.clone());
      if let Some((_, suffix)) = member.split_once("/original/") {
        let key = format!("original/{suffix}");
        original_suffixes
          .entry(key)
          .and_modify(|entry| *entry = None)
          .or_insert_with(|| Some(member.clone()));
      }
    }
    Self {
      exact_paths,
      original_suffixes,
    }
  }

  fn find_original_suffix(&self, suffix: &str) -> Option<String> {
    self.original_suffixes.get(suffix).cloned().flatten()
  }
}

fn find_archive_upload_member(
  url: &str,
  source_id: i32,
  sha1: Option<&str>,
  extension: Option<&str>,
  original_filename: &str,
  members: &ArchiveUploadIndex,
) -> Option<String> {
  if let Some(path) = upload_url_path(url) {
    let exact = path.trim_start_matches('/');
    if let Some(member) = members.exact_paths.get(exact) {
      return Some(member.clone());
    }
    if let Some((_, suffix)) = path.split_once("/original/") {
      if let Some(member) = members.find_original_suffix(&format!("original/{suffix}")) {
        return Some(member);
      }
    }
  }

  // Short-URL records do not reveal the physical `/original/...` path. Discourse's
  // BaseStore derives that path from the upload ID, SHA-1, and extension.
  let sha1 = sha1?.to_ascii_lowercase();
  if sha1.len() != 40 || !sha1.bytes().all(|byte| byte.is_ascii_hexdigit()) {
    return None;
  }
  let extension = extension
    .filter(|value| !value.is_empty())
    .map(str::to_string)
    .or_else(|| {
      Path::new(original_filename)
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_string)
    })
    .unwrap_or_default()
    .trim_start_matches('.')
    .to_string();
  let depth = discourse_upload_depth(source_id);
  let tree = sha1
    .chars()
    .take(depth)
    .map(|character| format!("{character}/"))
    .collect::<String>();
  let extension = if extension.is_empty() {
    String::new()
  } else {
    format!(".{extension}")
  };
  let suffix = format!("original/{}X/{tree}{sha1}{extension}", depth + 1);
  members.find_original_suffix(&suffix)
}

/// Match Discourse `BaseStore#get_depth_for`: ceil(log_16(id / 1000.0)), clamped at zero.
/// Integer thresholds avoid rounding differences around powers of 16.
fn discourse_upload_depth(source_id: i32) -> usize {
  if source_id <= 1_000 {
    return 0;
  }
  let mut depth = 0;
  let mut boundary = 1_000_i64;
  while i64::from(source_id) > boundary {
    depth += 1;
    boundary *= 16;
  }
  depth
}

fn upload_url_path(url: &str) -> Option<String> {
  if let Ok(parsed) = Url::parse(url) {
    return Some(parsed.path().to_string());
  }
  if url.starts_with("//") {
    return Url::parse(&format!("https:{url}"))
      .ok()
      .map(|parsed| parsed.path().to_string());
  }
  let path = url.split(['?', '#']).next()?;
  path.starts_with('/').then(|| path.to_string())
}

fn base62_sha1(sha1_hex: &str) -> Result<String> {
  let mut number = hex::decode(sha1_hex).context("invalid source SHA-1 digest")?;
  if number.len() != 20 {
    bail!("source SHA-1 digest must be 20 bytes");
  }
  const ALPHABET: &[u8; 62] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
  let mut encoded = Vec::new();
  while number.iter().any(|byte| *byte != 0) {
    let mut remainder = 0_u16;
    for byte in &mut number {
      let value = (remainder << 8) | u16::from(*byte);
      *byte = (value / 62) as u8;
      remainder = value % 62;
    }
    encoded.push(ALPHABET[usize::from(remainder)]);
  }
  if encoded.is_empty() {
    encoded.push(b'0');
  }
  encoded.reverse();
  String::from_utf8(encoded).context("base62 encoding produced invalid UTF-8")
}

async fn delete_pictrs_alias(
  client: &reqwest::Client,
  pictrs_url: &Url,
  api_key: Option<&str>,
  alias: &str,
) {
  let Ok(mut delete_url) = pictrs_url.join("internal/delete") else {
    return;
  };
  delete_url.query_pairs_mut().append_pair("alias", alias);
  let _ = client
    .post(delete_url)
    .header("X-Api-Token", api_key.unwrap_or_default())
    .send()
    .await;
}

#[derive(QueryableByName)]
struct SourceLike {
  #[diesel(sql_type = Integer)]
  id: i32,
  #[diesel(sql_type = Integer)]
  source_post_id: i32,
  #[diesel(sql_type = Integer)]
  topic_id: i32,
  #[diesel(sql_type = Integer)]
  post_number: i32,
  #[diesel(sql_type = Integer)]
  user_id: i32,
  #[diesel(sql_type = diesel::sql_types::Timestamptz)]
  created_at: DateTime<Utc>,
}

#[derive(QueryableByName)]
struct SourceBookmark {
  #[diesel(sql_type = BigInt)]
  id: i64,
  #[diesel(sql_type = BigInt)]
  user_id: i64,
  #[diesel(sql_type = Nullable<BigInt>)]
  bookmarkable_id: Option<i64>,
  #[diesel(sql_type = Nullable<Text>)]
  bookmarkable_type: Option<String>,
  #[diesel(sql_type = diesel::sql_types::Timestamptz)]
  created_at: DateTime<Utc>,
}

#[derive(QueryableByName)]
struct SourcePostLocation {
  #[diesel(sql_type = Integer)]
  topic_id: i32,
  #[diesel(sql_type = Integer)]
  post_number: i32,
  #[diesel(sql_type = Bool)]
  category_exists: bool,
  #[diesel(sql_type = Bool)]
  topic_deleted: bool,
}

#[derive(QueryableByName)]
struct SourceTopicArchetype {
  #[diesel(sql_type = Text)]
  archetype: String,
  #[diesel(sql_type = Bool)]
  deleted: bool,
  #[diesel(sql_type = Bool)]
  category_exists: bool,
}

#[derive(QueryableByName)]
struct SourceTopicTag {
  #[diesel(sql_type = Integer)]
  topic_id: i32,
  #[diesel(sql_type = Nullable<Integer>)]
  category_id: Option<i32>,
  #[diesel(sql_type = Integer)]
  tag_id: i32,
  #[diesel(sql_type = Text)]
  name: String,
}

#[derive(QueryableByName)]
struct CountResult {
  #[diesel(sql_type = BigInt)]
  count: i64,
}

#[derive(QueryableByName)]
struct InteractionSkipCounts {
  #[diesel(sql_type = BigInt)]
  skipped_likes: i64,
  #[diesel(sql_type = BigInt)]
  skipped_bookmarks: i64,
}

#[derive(QueryableByName)]
struct StoredFileKey {
  #[diesel(sql_type = Text)]
  storage_key: String,
}

#[derive(QueryableByName)]
struct TargetSourceMapping {
  #[diesel(sql_type = Text)]
  source_id: String,
  #[diesel(sql_type = BigInt)]
  target_id: i64,
}

#[derive(QueryableByName)]
struct SourceLegacyPost {
  #[diesel(sql_type = Integer)]
  topic_id: i32,
  #[diesel(sql_type = Integer)]
  source_post_id: i32,
  #[diesel(sql_type = Integer)]
  post_number: i32,
}

#[derive(QueryableByName)]
struct SourcePrivateMessagePost {
  #[diesel(sql_type = Integer)]
  id: i32,
  #[diesel(sql_type = Integer)]
  topic_id: i32,
  #[diesel(sql_type = Nullable<Integer>)]
  user_id: Option<i32>,
  #[diesel(sql_type = Text)]
  raw: String,
  #[diesel(sql_type = diesel::sql_types::Timestamptz)]
  created_at: DateTime<Utc>,
  #[diesel(sql_type = Nullable<diesel::sql_types::Timestamptz>)]
  updated_at: Option<DateTime<Utc>>,
  #[diesel(sql_type = Bool)]
  deleted: bool,
}

#[derive(QueryableByName)]
struct SourceParticipant {
  #[diesel(sql_type = Integer)]
  user_id: i32,
}

#[derive(QueryableByName)]
struct SourceChatTables {
  #[diesel(sql_type = Bool)]
  has_messages: bool,
  #[diesel(sql_type = Bool)]
  has_channels: bool,
  #[diesel(sql_type = Bool)]
  has_dm_channels: bool,
  #[diesel(sql_type = Bool)]
  has_dm_users: bool,
}

#[derive(QueryableByName)]
struct SourceChatDirectMessage {
  #[diesel(sql_type = BigInt)]
  id: i64,
  #[diesel(sql_type = BigInt)]
  direct_message_channel_id: i64,
  #[diesel(sql_type = Bool)]
  is_group: bool,
  #[diesel(sql_type = Nullable<Integer>)]
  user_id: Option<i32>,
  #[diesel(sql_type = Text)]
  raw: String,
  #[diesel(sql_type = diesel::sql_types::Timestamptz)]
  created_at: DateTime<Utc>,
  #[diesel(sql_type = Nullable<diesel::sql_types::Timestamptz>)]
  updated_at: Option<DateTime<Utc>>,
  #[diesel(sql_type = Bool)]
  deleted: bool,
  #[diesel(sql_type = Bool)]
  has_attachments: bool,
  #[diesel(sql_type = Bool)]
  has_structured_blocks: bool,
}

#[derive(QueryableByName)]
struct SourceDiscussionParent {
  #[diesel(sql_type = Integer)]
  id: i32,
  #[diesel(sql_type = Integer)]
  topic_id: i32,
  #[diesel(sql_type = Integer)]
  post_number: i32,
  #[diesel(sql_type = Integer)]
  post_type: i32,
  #[diesel(sql_type = Nullable<Integer>)]
  reply_to_post_number: Option<i32>,
}

#[derive(QueryableByName)]
struct SourceCommentPath {
  #[diesel(sql_type = Text)]
  source_id: String,
  #[diesel(sql_type = Text)]
  path: String,
}

#[derive(QueryableByName)]
struct ImportMappingCacheRow {
  #[diesel(sql_type = Text)]
  source_id: String,
  #[diesel(sql_type = BigInt)]
  target_id: i64,
}

async fn load_import_mapping_cache(
  pool: &mut DbPool<'_>,
  run_id: i64,
  entity_type: &str,
) -> Result<HashMap<String, i64>> {
  let mappings = diesel::sql_query(
    "SELECT source_id, target_id FROM discourse_import_mapping \
     WHERE run_id = $1 AND entity_type = $2",
  )
  .bind::<BigInt, _>(run_id)
  .bind::<Text, _>(entity_type)
  .load::<ImportMappingCacheRow>(&mut get_conn(pool).await?)
  .await
  .context("failed to preload Discourse import mappings")?;
  Ok(
    mappings
      .into_iter()
      .map(|mapping| (mapping.source_id, mapping.target_id))
      .collect(),
  )
}

#[derive(QueryableByName)]
struct SourcePoll {
  #[diesel(sql_type = BigInt)]
  id: i64,
  #[diesel(sql_type = BigInt)]
  post_id: i64,
  #[diesel(sql_type = Text)]
  name: String,
  #[diesel(sql_type = Nullable<Text>)]
  title: Option<String>,
  #[diesel(sql_type = Nullable<diesel::sql_types::Timestamptz>)]
  close_at: Option<DateTime<Utc>>,
  #[diesel(sql_type = Integer)]
  status: i32,
  #[diesel(sql_type = Integer)]
  results: i32,
}

#[derive(QueryableByName)]
struct SourcePollOption {
  #[diesel(sql_type = BigInt)]
  id: i64,
  #[diesel(sql_type = BigInt)]
  poll_id: i64,
  #[diesel(sql_type = Text)]
  html: String,
}

#[derive(QueryableByName)]
struct SourcePollVote {
  #[diesel(sql_type = BigInt)]
  poll_option_id: i64,
  #[diesel(sql_type = Nullable<BigInt>)]
  user_id: Option<i64>,
  #[diesel(sql_type = Integer)]
  rank: i32,
  #[diesel(sql_type = diesel::sql_types::Timestamptz)]
  created_at: DateTime<Utc>,
}

async fn read_historical_polls_for_posts(
  source: &mut AsyncPgConnection,
  source_post_ids: &[i32],
) -> Result<HashMap<i32, Vec<HistoricalPollReport>>> {
  if source_post_ids.is_empty() {
    return Ok(HashMap::new());
  }
  let polls = diesel::sql_query(
    "SELECT id, post_id, name, title, status, results, close_at AT TIME ZONE 'UTC' AS close_at \
     FROM polls WHERE post_id = ANY($1) ORDER BY post_id, id",
  )
  .bind::<Array<BigInt>, _>(
    &source_post_ids
      .iter()
      .map(|post_id| i64::from(*post_id))
      .collect::<Vec<_>>(),
  )
  .load::<SourcePoll>(source)
  .await
  .context("failed to batch-read Discourse polls")?;
  if polls.is_empty() {
    return Ok(HashMap::new());
  }
  let poll_ids = polls.iter().map(|poll| poll.id).collect::<Vec<_>>();
  let options = diesel::sql_query(
    "SELECT id, poll_id, html FROM poll_options WHERE poll_id = ANY($1) ORDER BY poll_id, id",
  )
  .bind::<Array<BigInt>, _>(&poll_ids)
  .load::<SourcePollOption>(source)
  .await
  .context("failed to batch-read Discourse poll options")?;
  let votes = diesel::sql_query(
    "SELECT poll_option_id, user_id, rank, created_at AT TIME ZONE 'UTC' AS created_at \
     FROM poll_votes WHERE poll_id = ANY($1) ORDER BY poll_id, poll_option_id, created_at, user_id NULLS LAST",
  )
  .bind::<Array<BigInt>, _>(&poll_ids)
  .load::<SourcePollVote>(source)
  .await
  .context("failed to batch-read Discourse poll votes")?;
  let mut votes_by_option = HashMap::<i64, Vec<HistoricalPollVote>>::new();
  for vote in votes {
    votes_by_option
      .entry(vote.poll_option_id)
      .or_default()
      .push(HistoricalPollVote {
        source_user_id: vote.user_id,
        rank: vote.rank,
        created_at: vote.created_at,
      });
  }
  let mut options_by_poll = HashMap::<i64, Vec<HistoricalPollOption>>::new();
  for option in options {
    options_by_poll
      .entry(option.poll_id)
      .or_default()
      .push(HistoricalPollOption {
        source_option_id: option.id,
        label: html_text(&option.html),
        votes: votes_by_option.remove(&option.id).unwrap_or_default(),
      });
  }
  let mut reports_by_post = HashMap::<i32, Vec<HistoricalPollReport>>::new();
  for poll in polls {
    let is_closed =
      poll.status == 1 || poll.close_at.is_some_and(|close_at| close_at <= Utc::now());
    reports_by_post
      .entry(poll.post_id as i32)
      .or_default()
      .push(HistoricalPollReport {
        source_poll_id: poll.id,
        source_post_id: i64::from(poll.post_id),
        prompt: poll
          .title
          .filter(|title| !title.trim().is_empty())
          .unwrap_or_else(|| poll.name),
        status: poll.status,
        results_visibility: poll.results,
        is_closed,
        // Discourse `on_vote` results are only visible to voters and the poll
        // author while open, so they cannot be copied into public content. Both
        // `on_vote` and `on_close` become public after close_at/status closes the
        // poll. `staff_only` results remain private even after closing.
        show_public_results: poll.results == 0 || (matches!(poll.results, 1 | 2) && is_closed),
        options: options_by_poll.remove(&poll.id).unwrap_or_default(),
      });
  }
  Ok(reports_by_post)
}

fn append_historical_polls(raw: &str, polls: &[HistoricalPollReport]) -> String {
  if polls.is_empty() {
    return raw.to_string();
  }
  let mut content = raw.to_string();
  content
    .push_str("\n\n---\n\n**Historical poll results (frozen at migration; not interactive):**\n");
  for poll in polls {
    content.push_str(&format!("\n{}\n", escape_markdown(&poll.prompt)));
    if !poll.show_public_results {
      content.push_str("*Results were hidden by the source poll settings at migration time.*\n");
      continue;
    }
    for option in &poll.options {
      content.push_str(&format!(
        "- {} — {} vote(s)\n",
        escape_markdown(&option.label),
        option.votes.len()
      ));
    }
  }
  content
}

fn html_text(input: &str) -> String {
  let mut text = String::with_capacity(input.len());
  let mut in_tag = false;
  for character in input.chars() {
    match character {
      '<' => in_tag = true,
      '>' => in_tag = false,
      _ if !in_tag => text.push(character),
      _ => {}
    }
  }
  text
    .replace("&amp;", "&")
    .replace("&lt;", "<")
    .replace("&gt;", ">")
    .replace("&quot;", "\"")
    .replace("&#39;", "'")
    .trim()
    .to_string()
}

fn escape_markdown(input: &str) -> String {
  input
    .replace('\\', "\\\\")
    .replace('*', "\\*")
    .replace('_', "\\_")
    .replace('[', "\\[")
    .replace(']', "\\]")
    .replace('(', "\\(")
    .replace(')', "\\)")
    .replace('`', "\\`")
}

fn merge_profile_fields(
  bio: Option<String>,
  location: Option<&str>,
  website: Option<&str>,
) -> Option<String> {
  let mut content = bio.unwrap_or_default();
  let mut details = Vec::new();
  if let Some(location) = location.filter(|value| !value.trim().is_empty()) {
    details.push(format!("**Location:** {}", escape_profile_text(location)));
  }
  if let Some(website) = website.filter(|value| !value.trim().is_empty()) {
    details.push(format!("**Website:** {}", escape_profile_text(website)));
  }
  if !details.is_empty() {
    if !content.trim().is_empty() {
      content.push_str("\n\n---\n\n");
    }
    content.push_str(&details.join("\n\n"));
  }
  (!content.trim().is_empty()).then_some(content)
}

fn escape_profile_text(input: &str) -> String {
  let one_line = input.split_whitespace().collect::<Vec<_>>().join(" ");
  let html_escaped = one_line
    .replace('&', "&amp;")
    .replace('<', "&lt;")
    .replace('>', "&gt;");
  escape_markdown(&html_escaped)
}

fn imported_object_ap_id(
  root: &str,
  fingerprint: &str,
  kind: &str,
  source_id: i64,
) -> Result<DbUrl> {
  Ok(
    Url::parse(&format!(
      "{root}/discourse-import/{fingerprint}/{kind}/{source_id}"
    ))?
    .into(),
  )
}

async fn load_multi_community_creator(
  pool: &mut DbPool<'_>,
  site_id: LocalSiteId,
) -> Result<Creator> {
  let conn = &mut lemmy_diesel_utils::connection::get_conn(pool).await?;
  diesel::sql_query(
    "SELECT person_id FROM local_user WHERE local_site_id = $1 ORDER BY admin DESC, id ASC LIMIT 1",
  )
  .bind::<Integer, _>(site_id.0)
  .get_result(conn)
  .await
  .context("import accounts before categories so a local creator exists for parent categories")
}

async fn multi_entry_exists(
  pool: &mut DbPool<'_>,
  multi_id: MultiCommunityId,
  community_id: CommunityId,
) -> Result<bool> {
  #[derive(QueryableByName)]
  struct Exists {
    #[diesel(sql_type = Bool)]
    found: bool,
  }
  let conn = &mut lemmy_diesel_utils::connection::get_conn(pool).await?;
  let row = diesel::sql_query(
    "SELECT EXISTS (SELECT 1 FROM multi_community_entry WHERE multi_community_id = $1 AND community_id = $2) AS found",
  )
  .bind::<Integer, _>(multi_id.0)
  .bind::<Integer, _>(community_id.0)
  .get_result::<Exists>(conn)
  .await?;
  Ok(row.found)
}

async fn resolve_community_name(
  pool: &mut DbPool<'_>,
  site_id: LocalSiteId,
  source_name: &str,
  source_id: i32,
  reserved: &HashSet<String>,
) -> Result<String> {
  let base = normalize_community_name(source_name, source_id);
  let existing = Community::read_from_name(pool, &base, None, Some(site_id), false)
    .await
    .map_err(convert_lemmy_error)?
    .is_some();
  if !existing && !reserved.contains(&base) {
    return Ok(base);
  }
  let suffix = format!("_c{source_id}");
  let prefix_len = 20_usize.saturating_sub(suffix.len());
  let candidate = format!(
    "{}{suffix}",
    base.chars().take(prefix_len).collect::<String>()
  );
  if Community::read_from_name(pool, &candidate, None, Some(site_id), false)
    .await
    .map_err(convert_lemmy_error)?
    .is_some()
    || reserved.contains(&candidate)
  {
    bail!("deterministic community alias {candidate} is already taken");
  }
  Ok(candidate)
}

async fn resolve_multi_community_name(
  pool: &mut DbPool<'_>,
  site_id: LocalSiteId,
  source_name: &str,
  source_id: i32,
  reserved: &HashSet<String>,
) -> Result<String> {
  let base = normalize_community_name(source_name, source_id);
  if MultiCommunity::read_from_name(pool, &base, None, Some(site_id), false)
    .await
    .map_err(convert_lemmy_error)?
    .is_none()
    && !reserved.contains(&base)
  {
    return Ok(base);
  }
  let suffix = format!("_c{source_id}");
  let prefix_len = 20_usize.saturating_sub(suffix.len());
  let candidate = format!(
    "{}{suffix}",
    base.chars().take(prefix_len).collect::<String>()
  );
  if MultiCommunity::read_from_name(pool, &candidate, None, Some(site_id), false)
    .await
    .map_err(convert_lemmy_error)?
    .is_some()
    || reserved.contains(&candidate)
  {
    bail!("deterministic multi-community alias {candidate} is already taken");
  }
  Ok(candidate)
}

fn descendant_category_ids(root: i32, categories: &[SourceCategory]) -> Vec<i32> {
  let mut descendants = Vec::new();
  let mut frontier = vec![root];
  while let Some(parent) = frontier.pop() {
    for category in categories
      .iter()
      .filter(|category| category.parent_category_id == Some(parent))
    {
      descendants.push(category.id);
      frontier.push(category.id);
    }
  }
  descendants
}

async fn load_target_site(pool: &mut DbPool<'_>, site_id: LocalSiteId) -> Result<TargetSite> {
  let conn = &mut lemmy_diesel_utils::connection::get_conn(pool).await?;
  diesel::sql_query(
    "SELECT s.id AS site_id, s.instance_id, ls.system_account, ls.hostname, ls.federation_enabled, \
     ls.file_upload_disabled, ls.file_max_upload_size_bytes, ls.file_allowed_mime_types \
     FROM local_site ls \
     JOIN site s ON s.id = ls.site_id WHERE ls.id = $1",
  )
  .bind::<Integer, _>(site_id.0)
  .get_result(conn)
  .await
  .context("target LocalSite does not exist")
}

async fn email_taken(pool: &mut DbPool<'_>, site_id: LocalSiteId, email: &str) -> Result<bool> {
  #[derive(QueryableByName)]
  struct Exists {
    #[diesel(sql_type = Bool)]
    taken: bool,
  }
  let conn = &mut lemmy_diesel_utils::connection::get_conn(pool).await?;
  let found = diesel::sql_query(
    "SELECT EXISTS (SELECT 1 FROM local_user WHERE local_site_id = $1 AND lower(email) = lower($2)) AS taken",
  )
  .bind::<Integer, _>(site_id.0)
  .bind::<Text, _>(email)
  .get_result::<Exists>(conn)
  .await?;
  Ok(found.taken)
}

async fn resolve_username(
  pool: &mut DbPool<'_>,
  site_id: LocalSiteId,
  source_username: &str,
  reserved: &HashSet<String>,
) -> Result<Option<String>> {
  if username_taken(pool, site_id, source_username, reserved).await? {
    Ok(None)
  } else {
    Ok(Some(source_username.to_string()))
  }
}

fn username_reservation_key(username: &str) -> String {
  username.to_lowercase()
}

async fn username_taken(
  pool: &mut DbPool<'_>,
  site_id: LocalSiteId,
  candidate: &str,
  reserved: &HashSet<String>,
) -> Result<bool> {
  Ok(
    reserved.contains(&username_reservation_key(candidate))
      || Person::read_from_name(pool, candidate, None, Some(site_id), false)
        .await
        .map_err(convert_lemmy_error)?
        .is_some(),
  )
}

async fn read_mapped_person_name(pool: &mut DbPool<'_>, target_id: i64) -> Result<String> {
  diesel::sql_query("SELECT name FROM person WHERE id = $1")
    .bind::<Integer, _>(target_id as i32)
    .get_result::<MappedPersonName>(&mut get_conn(pool).await?)
    .await
    .map(|person| person.name)
    .context("an existing import mapping points to a missing target person")
}

fn convert_lemmy_error(error: lemmy_utils::error::LemmyError) -> anyhow::Error {
  anyhow!(error.to_string())
}

async fn update_mapped_person_username(
  pool: &mut DbPool<'_>,
  site_id: LocalSiteId,
  target_id: i64,
  source_username: &str,
  protocol_and_hostname: &str,
) -> Result<()> {
  #[derive(QueryableByName)]
  struct NameTaken {
    #[diesel(sql_type = Bool)]
    taken: bool,
  }

  let target_person_id = lemmy_db_schema_file::PersonId(target_id as i32);
  let taken = diesel::sql_query(
    "SELECT EXISTS (SELECT 1 FROM person \
     WHERE origin_local_site_id = $1 AND lower(name) = lower($2) AND id <> $3) AS taken",
  )
  .bind::<Integer, _>(site_id.0)
  .bind::<Text, _>(source_username)
  .bind::<Integer, _>(target_person_id.0)
  .get_result::<NameTaken>(&mut get_conn(pool).await?)
  .await?
  .taken;
  if taken {
    bail!(
      "cannot restore source username {source_username:?} for already imported account {target_id}; another account uses that name"
    );
  }

  let actor_id = Person::generate_local_actor_url(source_username, protocol_and_hostname)
    .map_err(convert_lemmy_error)?;
  update_imported_person_username(pool, site_id, target_person_id, source_username, actor_id)
    .await
    .map_err(convert_lemmy_error)
    .context("failed to restore an imported account's original username")?;
  Ok(())
}

fn normalize_community_name(source: &str, source_id: i32) -> String {
  let mut result = String::new();
  let mut previous_separator = false;
  for character in source.chars() {
    let supported_script = ('\u{3400}'..='\u{9fff}').contains(&character)
      || ('\u{3040}'..='\u{30ff}').contains(&character)
      || ('\u{ac00}'..='\u{d7af}').contains(&character);
    if character.is_ascii_alphanumeric() || character == '_' || supported_script {
      result.push(if character.is_ascii() {
        character.to_ascii_lowercase()
      } else {
        character
      });
      previous_separator = false;
    } else if !previous_separator && !result.is_empty() {
      result.push('_');
      previous_separator = true;
    }
  }
  let result = result
    .trim_matches('_')
    .chars()
    .take(20)
    .collect::<String>();
  if result.chars().count() >= 2 {
    result
  } else {
    format!("user_{source_id}")
  }
}

fn normalize_tag_name(source: &str) -> String {
  let mut result = String::new();
  let mut separator = false;
  for character in source.chars() {
    if character.is_ascii_alphanumeric() || character == '_' {
      result.push(character.to_ascii_lowercase());
      separator = false;
    } else if !separator && !result.is_empty() {
      result.push('_');
      separator = true;
    }
  }
  result.trim_matches('_').chars().take(200).collect()
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
  value.chars().take(max_chars).collect()
}

fn unique_tag_name(source: &str, source_tag_id: i32, reserved: &HashSet<String>) -> String {
  let mut base = normalize_tag_name(source);
  if base.is_empty() {
    base = format!("tag{source_tag_id}");
  }
  if !reserved.contains(&base) {
    return base;
  }
  let mut suffix = 0_u32;
  loop {
    let extra = if suffix == 0 {
      format!("_d{source_tag_id}")
    } else {
      format!("_d{source_tag_id}_{suffix}")
    };
    let prefix = base
      .chars()
      .take(255_usize.saturating_sub(extra.len()))
      .collect::<String>();
    let candidate = format!("{prefix}{extra}");
    if !reserved.contains(&candidate) {
      return candidate;
    }
    suffix += 1;
  }
}
