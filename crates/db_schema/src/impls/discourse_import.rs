use crate::{
  impls::presence::{ensure_local_person_site, ensure_private_message_site},
  source::{
    comment::{Comment, CommentActions, CommentInsertForm, CommentLikeForm},
    community::{Community, CommunityInsertForm},
    community_tag::{CommunityTag, CommunityTagInsertForm},
    local_site::LocalSite,
    local_user::{LocalUser, LocalUserInsertForm},
    multi_community::{MultiCommunity, MultiCommunityInsertForm},
    person::{Person, PersonActions, PersonInsertForm},
    post::{Post, PostActions, PostInsertForm, PostLikeForm},
    private_message::{PrivateMessage, PrivateMessageInsertForm},
  },
  traits::Likeable,
};
use chrono::{DateTime, Utc};
use diesel::{
  ExpressionMethods, OptionalExtension, QueryDsl, QueryableByName,
  dsl::insert_into,
  sql_types::{Array, BigInt, Bool, Integer, Nullable, Text, Timestamptz},
};
use diesel_async::{AsyncConnection, RunQueryDsl};
use lemmy_db_schema_file::{
  PersonId,
  newtypes::{CommentId, LanguageId, LocalSiteId, PostId, PrivateMessageId},
  schema::person,
};
use lemmy_diesel_utils::{
  connection::{DbPool, get_conn},
  traits::Crud,
};
use lemmy_utils::error::{LemmyErrorType, LemmyResult};

#[derive(QueryableByName, Debug, Clone)]
pub struct DiscourseImportRun {
  #[diesel(sql_type = BigInt)]
  pub id: i64,
  #[diesel(sql_type = Text)]
  pub status: String,
}

/// The source and target fields needed to insert one imported discussion reply.
pub struct ImportedDiscussionComment {
  pub source_id: String,
  pub creator_id: i32,
  pub post_id: i32,
  pub community_id: i32,
  pub content: String,
  pub published_at: DateTime<Utc>,
  pub updated_at: Option<DateTime<Utc>>,
  pub deleted: bool,
  pub ap_id: String,
  pub parent_path: Option<String>,
}

pub struct ImportedDiscussionTopic {
  pub source_topic_id: String,
  pub source_post_id: String,
  pub name: String,
  pub creator_id: i32,
  pub community_id: i32,
  pub body: String,
  pub locked: bool,
  pub published_at: DateTime<Utc>,
  pub updated_at: Option<DateTime<Utc>>,
  pub deleted: bool,
  pub ap_id: String,
}

#[derive(QueryableByName)]
pub struct ImportedDiscussionTopicTarget {
  #[diesel(sql_type = Text)]
  pub source_topic_id: String,
  #[diesel(sql_type = Text)]
  pub source_post_id: String,
  #[diesel(sql_type = Integer)]
  pub target_id: i32,
}

#[derive(QueryableByName)]
pub struct ImportedDiscussionCommentTarget {
  #[diesel(sql_type = Text)]
  pub source_id: String,
  #[diesel(sql_type = Integer)]
  pub target_id: i32,
  #[diesel(sql_type = Text)]
  pub path: String,
}

pub async fn create_imported_discussion_topics(
  pool: &mut DbPool<'_>,
  run_id: i64,
  local_site_id: LocalSiteId,
  topics: &[ImportedDiscussionTopic],
) -> LemmyResult<Vec<ImportedDiscussionTopicTarget>> {
  if topics.is_empty() {
    return Ok(Vec::new());
  }
  let source_topic_ids = topics
    .iter()
    .map(|topic| topic.source_topic_id.clone())
    .collect::<Vec<_>>();
  let source_post_ids = topics
    .iter()
    .map(|topic| topic.source_post_id.clone())
    .collect::<Vec<_>>();
  let names = topics
    .iter()
    .map(|topic| topic.name.clone())
    .collect::<Vec<_>>();
  let creator_ids = topics
    .iter()
    .map(|topic| topic.creator_id)
    .collect::<Vec<_>>();
  let community_ids = topics
    .iter()
    .map(|topic| topic.community_id)
    .collect::<Vec<_>>();
  let bodies = topics
    .iter()
    .map(|topic| topic.body.clone())
    .collect::<Vec<_>>();
  let locked = topics.iter().map(|topic| topic.locked).collect::<Vec<_>>();
  let published_at = topics
    .iter()
    .map(|topic| topic.published_at)
    .collect::<Vec<_>>();
  let updated_at = topics
    .iter()
    .map(|topic| topic.updated_at)
    .collect::<Vec<_>>();
  let deleted = topics.iter().map(|topic| topic.deleted).collect::<Vec<_>>();
  let ap_ids = topics
    .iter()
    .map(|topic| topic.ap_id.clone())
    .collect::<Vec<_>>();

  let conn = &mut get_conn(pool).await?;
  conn
    .transaction::<Vec<ImportedDiscussionTopicTarget>, lemmy_utils::error::LemmyError, _>(
      async |conn| {
        let targets = diesel::sql_query(
          "WITH input AS ( \
             SELECT * FROM unnest( \
               $1::text[], $2::text[], $3::text[], $4::integer[], $5::integer[], \
               $6::text[], $7::boolean[], $8::timestamptz[], $9::timestamptz[], \
               $10::boolean[], $11::text[] \
             ) AS rows(source_topic_id, source_post_id, name, creator_id, community_id, \
               body, locked, published_at, updated_at, deleted, ap_id) \
           ), inserted AS ( \
             INSERT INTO post (name, creator_id, community_id, body, locked, published_at, \
               updated_at, deleted, ap_id, local, origin_local_site_id) \
             SELECT name, creator_id, community_id, body, locked, published_at, updated_at, \
               deleted, ap_id::varchar, TRUE, $12 FROM input \
             RETURNING id, ap_id \
           ) \
           SELECT input.source_topic_id, input.source_post_id, inserted.id AS target_id \
           FROM inserted JOIN input ON input.ap_id = inserted.ap_id",
        )
        .bind::<Array<Text>, _>(&source_topic_ids)
        .bind::<Array<Text>, _>(&source_post_ids)
        .bind::<Array<Text>, _>(&names)
        .bind::<Array<Integer>, _>(&creator_ids)
        .bind::<Array<Integer>, _>(&community_ids)
        .bind::<Array<Text>, _>(&bodies)
        .bind::<Array<Bool>, _>(&locked)
        .bind::<Array<Timestamptz>, _>(&published_at)
        .bind::<Array<Nullable<Timestamptz>>, _>(&updated_at)
        .bind::<Array<Bool>, _>(&deleted)
        .bind::<Array<Text>, _>(&ap_ids)
        .bind::<Integer, _>(local_site_id.0)
        .load::<ImportedDiscussionTopicTarget>(conn)
        .await?;
        if targets.len() != topics.len() {
          return Err(LemmyErrorType::CouldntCreate.into());
        }

        let target_ids = targets
          .iter()
          .map(|target| target.target_id)
          .collect::<Vec<_>>();
        let mapped_source_topic_ids = targets
          .iter()
          .map(|target| target.source_topic_id.clone())
          .collect::<Vec<_>>();
        let mapped_source_post_ids = targets
          .iter()
          .map(|target| target.source_post_id.clone())
          .collect::<Vec<_>>();
        let source_mapping_count = diesel::sql_query(
          "INSERT INTO discourse_import_mapping (run_id, entity_type, source_id, target_id) \
           SELECT $1, mappings.entity_type, mappings.source_id, mappings.target_id::bigint \
           FROM ( \
             SELECT 'topic'::text AS entity_type, source_topic_id AS source_id, target_id \
             FROM unnest($2::text[], $3::integer[]) AS topics(source_topic_id, target_id) \
             UNION ALL \
             SELECT 'source_discussion_post'::text, source_post_id, target_id \
             FROM unnest($4::text[], $3::integer[]) AS posts(source_post_id, target_id) \
           ) mappings \
           ON CONFLICT (run_id, entity_type, source_id) DO UPDATE \
             SET target_id = EXCLUDED.target_id \
             WHERE discourse_import_mapping.target_id = EXCLUDED.target_id",
        )
        .bind::<BigInt, _>(run_id)
        .bind::<Array<Text>, _>(&mapped_source_topic_ids)
        .bind::<Array<Integer>, _>(&target_ids)
        .bind::<Array<Text>, _>(&mapped_source_post_ids)
        .execute(conn)
        .await?;
        if source_mapping_count != topics.len() * 2 {
          return Err(
            LemmyErrorType::Unknown(
              "one or more imported topic mappings conflict with an existing target".to_string(),
            )
            .into(),
          );
        }

        diesel::sql_query(
          "INSERT INTO post_site (local_site_id, post_id) \
           SELECT $1, target_id FROM unnest($2::integer[]) AS targets(target_id) \
           ON CONFLICT (local_site_id, post_id) DO NOTHING",
        )
        .bind::<Integer, _>(local_site_id.0)
        .bind::<Array<Integer>, _>(&target_ids)
        .execute(conn)
        .await?;
        Ok(targets)
      },
    )
    .await
}

pub async fn record_import_mappings(
  pool: &mut DbPool<'_>,
  run_id: i64,
  entity_type: &str,
  source_ids: &[String],
  target_ids: &[i64],
) -> LemmyResult<()> {
  if source_ids.len() != target_ids.len() {
    return Err(LemmyErrorType::InvalidName.into());
  }
  if source_ids.is_empty() {
    return Ok(());
  }
  let conn = &mut get_conn(pool).await?;
  let mapped_count = diesel::sql_query(
    "INSERT INTO discourse_import_mapping (run_id, entity_type, source_id, target_id) \
     SELECT $1, $2, source_id, target_id FROM unnest($3::text[], $4::bigint[]) \
       AS mappings(source_id, target_id) \
     ON CONFLICT (run_id, entity_type, source_id) DO UPDATE \
       SET target_id = EXCLUDED.target_id \
       WHERE discourse_import_mapping.target_id = EXCLUDED.target_id",
  )
  .bind::<BigInt, _>(run_id)
  .bind::<Text, _>(entity_type)
  .bind::<Array<Text>, _>(source_ids)
  .bind::<Array<BigInt>, _>(target_ids)
  .execute(conn)
  .await?;
  if mapped_count != source_ids.len() {
    return Err(
      LemmyErrorType::Unknown(format!(
        "one or more imported {entity_type} mappings conflict with an existing target"
      ))
      .into(),
    );
  }
  Ok(())
}

/// Batch-create discussion replies without per-comment transactions or media
/// synchronization. Media references are rewritten after all uploads exist.
pub async fn create_imported_discussion_comments(
  pool: &mut DbPool<'_>,
  run_id: i64,
  local_site_id: LocalSiteId,
  comments: &[ImportedDiscussionComment],
) -> LemmyResult<Vec<ImportedDiscussionCommentTarget>> {
  if comments.is_empty() {
    return Ok(Vec::new());
  }
  let source_ids = comments
    .iter()
    .map(|comment| comment.source_id.clone())
    .collect::<Vec<_>>();
  let creator_ids = comments
    .iter()
    .map(|comment| comment.creator_id)
    .collect::<Vec<_>>();
  let post_ids = comments
    .iter()
    .map(|comment| comment.post_id)
    .collect::<Vec<_>>();
  let community_ids = comments
    .iter()
    .map(|comment| comment.community_id)
    .collect::<Vec<_>>();
  let contents = comments
    .iter()
    .map(|comment| comment.content.clone())
    .collect::<Vec<_>>();
  let published_at = comments
    .iter()
    .map(|comment| comment.published_at)
    .collect::<Vec<_>>();
  let updated_at = comments
    .iter()
    .map(|comment| comment.updated_at)
    .collect::<Vec<_>>();
  let deleted = comments
    .iter()
    .map(|comment| comment.deleted)
    .collect::<Vec<_>>();
  let ap_ids = comments
    .iter()
    .map(|comment| comment.ap_id.clone())
    .collect::<Vec<_>>();
  let parent_paths = comments
    .iter()
    .map(|comment| comment.parent_path.clone())
    .collect::<Vec<_>>();

  let conn = &mut get_conn(pool).await?;
  conn
    .transaction::<Vec<ImportedDiscussionCommentTarget>, lemmy_utils::error::LemmyError, _>(
      async |conn| {
        let targets = diesel::sql_query(
          "WITH input AS ( \
             SELECT * FROM unnest( \
               $1::text[], $2::integer[], $3::integer[], $4::integer[], $5::text[], \
               $6::timestamptz[], $7::timestamptz[], $8::boolean[], $9::text[], $10::text[] \
             ) AS rows(source_id, creator_id, post_id, community_id, content, \
               published_at, updated_at, deleted, ap_id, parent_path) \
           ), inserted AS ( \
             INSERT INTO comment (creator_id, post_id, community_id, content, published_at, \
               updated_at, deleted, ap_id, local, origin_local_site_id, path) \
             SELECT creator_id, post_id, community_id, content, published_at, updated_at, \
               deleted, ap_id::varchar, TRUE, $11, COALESCE(parent_path, '0')::ltree \
             FROM input RETURNING id, ap_id, path \
           ) \
           SELECT input.source_id, inserted.id AS target_id, inserted.path::text AS path \
           FROM inserted JOIN input ON input.ap_id = inserted.ap_id",
        )
        .bind::<Array<Text>, _>(&source_ids)
        .bind::<Array<Integer>, _>(&creator_ids)
        .bind::<Array<Integer>, _>(&post_ids)
        .bind::<Array<Integer>, _>(&community_ids)
        .bind::<Array<Text>, _>(&contents)
        .bind::<Array<Timestamptz>, _>(&published_at)
        .bind::<Array<Nullable<Timestamptz>>, _>(&updated_at)
        .bind::<Array<Bool>, _>(&deleted)
        .bind::<Array<Text>, _>(&ap_ids)
        .bind::<Array<Nullable<Text>>, _>(&parent_paths)
        .bind::<Integer, _>(local_site_id.0)
        .load::<ImportedDiscussionCommentTarget>(conn)
        .await?;
        if targets.len() != comments.len() {
          return Err(LemmyErrorType::CouldntCreate.into());
        }

        let target_ids = targets
          .iter()
          .map(|target| target.target_id)
          .collect::<Vec<_>>();
        let mapped_source_ids = targets
          .iter()
          .map(|target| target.source_id.clone())
          .collect::<Vec<_>>();
        let mapped_count = diesel::sql_query(
          "INSERT INTO discourse_import_mapping (run_id, entity_type, source_id, target_id) \
           SELECT $1, 'source_discussion_post', source_id, target_id::bigint \
           FROM unnest($2::text[], $3::integer[]) AS mappings(source_id, target_id) \
           ON CONFLICT (run_id, entity_type, source_id) DO UPDATE \
             SET target_id = EXCLUDED.target_id \
             WHERE discourse_import_mapping.target_id = EXCLUDED.target_id",
        )
        .bind::<BigInt, _>(run_id)
        .bind::<Array<Text>, _>(&mapped_source_ids)
        .bind::<Array<Integer>, _>(&target_ids)
        .execute(conn)
        .await?;
        if mapped_count != comments.len() {
          return Err(
            LemmyErrorType::Unknown(
              "one or more imported reply mappings conflict with an existing target".to_string(),
            )
            .into(),
          );
        }

        diesel::sql_query(
          "INSERT INTO comment_site (local_site_id, comment_id) \
           SELECT $1, target_id FROM unnest($2::integer[]) AS targets(target_id) \
           ON CONFLICT (local_site_id, comment_id) DO NOTHING",
        )
        .bind::<Integer, _>(local_site_id.0)
        .bind::<Array<Integer>, _>(&target_ids)
        .execute(conn)
        .await?;
        Ok(targets)
      },
    )
    .await
}

/// Whether a phase reached a durable completed state for this run.
pub async fn phase_completed(pool: &mut DbPool<'_>, run_id: i64, phase: &str) -> LemmyResult<bool> {
  #[derive(QueryableByName)]
  struct Phase {
    #[diesel(sql_type = Text)]
    status: String,
  }
  let conn = &mut get_conn(pool).await?;
  Ok(
    diesel::sql_query("SELECT status FROM discourse_import_phase WHERE run_id = $1 AND phase = $2")
      .bind::<BigInt, _>(run_id)
      .bind::<Text, _>(phase)
      .get_result::<Phase>(conn)
      .await
      .optional()?
      .is_some_and(|phase| phase.status == "completed"),
  )
}

/// Return a durable phase report only when the phase completed successfully.
pub async fn completed_phase_report(
  pool: &mut DbPool<'_>,
  site_id: LocalSiteId,
  _source_fingerprint: &str,
  phase: &str,
  report_key: &str,
) -> LemmyResult<Option<serde_json::Value>> {
  #[derive(QueryableByName)]
  struct PhaseReport {
    #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::Jsonb>)]
    report: Option<serde_json::Value>,
  }
  let conn = &mut get_conn(pool).await?;
  let row = diesel::sql_query(
    "SELECT latest.report -> $3 AS report \
     FROM ( \
       SELECT id, report FROM discourse_import_run \
       WHERE local_site_id = $1 ORDER BY updated_at DESC, id DESC LIMIT 1 \
     ) latest \
     JOIN discourse_import_phase p ON p.run_id = latest.id \
     WHERE p.phase = $2 AND p.status = 'completed'",
  )
  .bind::<Integer, _>(site_id.0)
  .bind::<Text, _>(phase)
  .bind::<Text, _>(report_key)
  .get_result::<PhaseReport>(conn)
  .await
  .optional()?;
  Ok(row.and_then(|row| row.report))
}

/// Create the site-owned identity and its source mapping atomically.
pub async fn create_imported_account(
  pool: &mut DbPool<'_>,
  run_id: i64,
  source_user_id: &str,
  local_site_id: LocalSiteId,
  person_form: &PersonInsertForm,
  local_user_form: &LocalUserInsertForm,
  languages: Vec<LanguageId>,
) -> LemmyResult<(Person, LocalUser)> {
  if person_form.origin_local_site_id != Some(local_site_id)
    || local_user_form.local_site_id != local_site_id
    || local_user_form
      .password_encrypted
      .as_deref()
      .is_some_and(|hash| !super::password::is_supported_password_verifier(hash))
  {
    return Err(LemmyErrorType::InvalidName.into());
  }
  let conn = &mut get_conn(pool).await?;
  conn
    .transaction::<(Person, LocalUser), lemmy_utils::error::LemmyError, _>(async |conn| {
      LocalSite::lock_actor_name_changes(conn, local_site_id).await?;
      // Discourse usernames can be valid source identities while failing
      // Lemmy's public signup-name policy. Imports preserve the source value;
      // ordinary account creation continues to use Person::create validation.
      let person = insert_into(person::table)
        .values(person_form)
        .get_result::<Person>(conn)
        .await?;
      let inner_pool = &mut conn.into();
      ensure_local_person_site(inner_pool, local_site_id, person.id).await?;
      let mut local_user_form = local_user_form.clone();
      local_user_form.person_id = person.id;
      let local_user = if local_user_form.password_encrypted.is_some() {
        LocalUser::create_with_password_verifier(inner_pool, &local_user_form, languages).await?
      } else {
        LocalUser::create_without_password_verifier(inner_pool, &local_user_form, languages).await?
      };
      record_mapping(
        inner_pool,
        run_id,
        "user",
        source_user_id,
        i64::from(person.id.0),
      )
      .await?;
      Ok((person, local_user))
    })
    .await
}

/// Update a previously imported username without rewriting the source value.
pub async fn update_imported_person_username(
  pool: &mut DbPool<'_>,
  local_site_id: LocalSiteId,
  person_id: PersonId,
  name: &str,
  ap_id: lemmy_diesel_utils::dburl::DbUrl,
) -> LemmyResult<Person> {
  let conn = &mut get_conn(pool).await?;
  conn
    .transaction::<Person, lemmy_utils::error::LemmyError, _>(async |conn| {
      LocalSite::lock_actor_name_changes(conn, local_site_id).await?;
      diesel::update(
        person::table
          .find(person_id)
          .filter(person::origin_local_site_id.eq(local_site_id)),
      )
      .set((person::name.eq(name), person::ap_id.eq(ap_id)))
      .get_result::<Person>(conn)
      .await
      .map_err(Into::into)
    })
    .await
}

/// Create a community and its source mapping in the same transaction.
pub async fn create_imported_community(
  pool: &mut DbPool<'_>,
  run_id: i64,
  source_category_id: &str,
  local_site_id: LocalSiteId,
  form: &CommunityInsertForm,
) -> LemmyResult<Community> {
  if form.origin_local_site_id != Some(local_site_id) {
    return Err(LemmyErrorType::InvalidName.into());
  }
  let conn = &mut get_conn(pool).await?;
  conn
    .transaction::<Community, lemmy_utils::error::LemmyError, _>(async |conn| {
      let inner_pool = &mut conn.into();
      let community = Community::create(inner_pool, form).await?;
      record_mapping(
        inner_pool,
        run_id,
        "category_community",
        source_category_id,
        i64::from(community.id.0),
      )
      .await?;
      Ok(community)
    })
    .await
}

/// Create a multi-community and its source mapping atomically.
pub async fn create_imported_multi_community(
  pool: &mut DbPool<'_>,
  run_id: i64,
  source_category_id: &str,
  local_site_id: LocalSiteId,
  form: &MultiCommunityInsertForm,
) -> LemmyResult<MultiCommunity> {
  if form.origin_local_site_id != Some(local_site_id) {
    return Err(LemmyErrorType::InvalidName.into());
  }
  let conn = &mut get_conn(pool).await?;
  conn
    .transaction::<MultiCommunity, lemmy_utils::error::LemmyError, _>(async |conn| {
      let inner_pool = &mut conn.into();
      let multi = MultiCommunity::create(inner_pool, form).await?;
      record_mapping(
        inner_pool,
        run_id,
        "category_multi_community",
        source_category_id,
        i64::from(multi.id.0),
      )
      .await?;
      Ok(multi)
    })
    .await
}

/// Create a community-scoped tag and its source mapping atomically.
pub async fn create_imported_community_tag(
  pool: &mut DbPool<'_>,
  run_id: i64,
  source_tag_key: &str,
  form: &CommunityTagInsertForm,
) -> LemmyResult<CommunityTag> {
  let conn = &mut get_conn(pool).await?;
  conn
    .transaction::<CommunityTag, lemmy_utils::error::LemmyError, _>(async |conn| {
      let inner_pool = &mut conn.into();
      let tag = CommunityTag::create(inner_pool, form).await?;
      record_mapping(
        inner_pool,
        run_id,
        "category_tag",
        source_tag_key,
        i64::from(tag.id.0),
      )
      .await?;
      Ok(tag)
    })
    .await
}

/// Create a discussion starter and both source mappings atomically.
pub async fn create_imported_post(
  pool: &mut DbPool<'_>,
  run_id: i64,
  source_topic_id: &str,
  source_post_id: &str,
  local_site_id: LocalSiteId,
  form: &PostInsertForm,
) -> LemmyResult<Post> {
  if form.origin_local_site_id != Some(local_site_id) {
    return Err(LemmyErrorType::InvalidName.into());
  }
  let conn = &mut get_conn(pool).await?;
  conn
    .transaction::<Post, lemmy_utils::error::LemmyError, _>(async |conn| {
      let inner_pool = &mut conn.into();
      let post = Post::create(inner_pool, form).await?;
      record_mapping(
        inner_pool,
        run_id,
        "topic",
        source_topic_id,
        i64::from(post.id.0),
      )
      .await?;
      record_mapping(
        inner_pool,
        run_id,
        "source_discussion_post",
        source_post_id,
        i64::from(post.id.0),
      )
      .await?;
      Ok(post)
    })
    .await
}

/// Create a reply and its source mapping atomically.
pub async fn create_imported_comment(
  pool: &mut DbPool<'_>,
  run_id: i64,
  source_post_id: &str,
  local_site_id: LocalSiteId,
  form: &CommentInsertForm,
  parent_path: Option<&diesel_ltree::Ltree>,
) -> LemmyResult<Comment> {
  if form.origin_local_site_id != Some(local_site_id) {
    return Err(LemmyErrorType::InvalidName.into());
  }
  let conn = &mut get_conn(pool).await?;
  conn
    .transaction::<Comment, lemmy_utils::error::LemmyError, _>(async |conn| {
      let inner_pool = &mut conn.into();
      let comment = Comment::create(inner_pool, form, parent_path).await?;
      record_mapping(
        inner_pool,
        run_id,
        "source_discussion_post",
        source_post_id,
        i64::from(comment.id.0),
      )
      .await?;
      Ok(comment)
    })
    .await
}

/// Create a private-message copy, both site-presence edges, and its source mapping atomically.
pub async fn create_imported_private_message(
  pool: &mut DbPool<'_>,
  run_id: i64,
  source_key: &str,
  source_post_id: &str,
  local_site_id: LocalSiteId,
  notification_read: bool,
  form: &PrivateMessageInsertForm,
) -> LemmyResult<PrivateMessage> {
  if form.origin_local_site_id != Some(local_site_id) || form.local != Some(true) {
    return Err(LemmyErrorType::InvalidName.into());
  }
  let conn = &mut get_conn(pool).await?;
  conn
    .transaction::<PrivateMessage, lemmy_utils::error::LemmyError, _>(async |conn| {
      let inner_pool = &mut conn.into();
      let message = PrivateMessage::create(inner_pool, form).await?;
      // `PrivateMessage::create` normally adds sender presence to the sender's
      // origin site. Imported messages belong only to the selected target site,
      // so remove any site edge it added before assigning both participant roles.
      diesel::sql_query(
        "DELETE FROM private_message_site WHERE private_message_id = $1 AND local_site_id <> $2",
      )
      .bind::<Integer, _>(message.id.0)
      .bind::<Integer, _>(local_site_id.0)
      .execute(&mut get_conn(inner_pool).await?)
      .await?;
      ensure_private_message_site(inner_pool, local_site_id, message.id, "both").await?;
      diesel::sql_query(
        "UPDATE private_message_site SET role = 'both' \
         WHERE local_site_id = $1 AND private_message_id = $2",
      )
      .bind::<Integer, _>(local_site_id.0)
      .bind::<Integer, _>(message.id.0)
      .execute(&mut get_conn(inner_pool).await?)
      .await?;
      ensure_imported_private_message_notification(inner_pool, message.id, notification_read)
        .await?;
      record_mapping(
        inner_pool,
        run_id,
        "private_message_sender",
        source_post_id,
        i64::from(form.creator_id.0),
      )
      .await?;
      record_mapping(
        inner_pool,
        run_id,
        "private_message_recipient",
        source_key,
        i64::from(form.recipient_id.0),
      )
      .await?;
      record_mapping(
        inner_pool,
        run_id,
        "private_message",
        source_key,
        i64::from(message.id.0),
      )
      .await?;
      Ok(message)
    })
    .await
}

/// Add the normal recipient notification without invoking hooks, emails, or activity delivery.
/// This makes an imported message visible in Lemmy's message notification view while preserving
/// the import path's no-side-effects guarantee.
pub async fn ensure_imported_private_message_notification(
  pool: &mut DbPool<'_>,
  private_message_id: PrivateMessageId,
  read: bool,
) -> LemmyResult<()> {
  let conn = &mut get_conn(pool).await?;
  diesel::sql_query(
    "INSERT INTO notification (recipient_id, creator_id, kind, private_message_id, read, published_at) \
     SELECT pm.recipient_id, pm.creator_id, 'PrivateMessage'::notification_type_enum, \
       pm.id, $2, pm.published_at \
     FROM private_message pm WHERE pm.id = $1 AND NOT EXISTS ( \
       SELECT 1 FROM notification n WHERE n.private_message_id = pm.id \
         AND n.recipient_id = pm.recipient_id AND n.kind = 'PrivateMessage'::notification_type_enum) \
     ON CONFLICT DO NOTHING",
  )
  .bind::<Integer, _>(private_message_id.0)
  .bind::<Bool, _>(read)
  .execute(conn)
  .await?;
  Ok(())
}

/// Import a vote with the normal aggregate update path and a resumable source mapping.
pub async fn create_imported_vote(
  pool: &mut DbPool<'_>,
  run_id: i64,
  source_action_id: &str,
  person_id: PersonId,
  target_id: i32,
  is_post: bool,
  voted_at: DateTime<Utc>,
) -> LemmyResult<bool> {
  let conn = &mut get_conn(pool).await?;
  conn
    .transaction::<bool, lemmy_utils::error::LemmyError, _>(async |conn| {
      let inner_pool = &mut conn.into();
      if read_mapping(inner_pool, run_id, "like", source_action_id)
        .await?
        .is_some()
      {
        return Ok(false);
      }
      let target = if is_post {
        let post_id = PostId(target_id);
        let post = Post::read(inner_pool, post_id).await?;
        PostActions::like(
          inner_pool,
          &PostLikeForm::new(post_id, person_id, Some(true)),
        )
        .await?;
        PersonActions::like(inner_pool, person_id, post.creator_id, None, Some(true)).await?;
        diesel::sql_query(
          "UPDATE post_actions SET voted_at = $3 WHERE person_id = $1 AND post_id = $2",
        )
        .bind::<Integer, _>(person_id.0)
        .bind::<Integer, _>(target_id)
        .bind::<Timestamptz, _>(voted_at)
        .execute(&mut get_conn(inner_pool).await?)
        .await?;
        i64::from(target_id)
      } else {
        let comment_id = CommentId(target_id);
        let comment = Comment::read(inner_pool, comment_id).await?;
        CommentActions::like(
          inner_pool,
          &CommentLikeForm::new(comment_id, person_id, Some(true)),
        )
        .await?;
        PersonActions::like(inner_pool, person_id, comment.creator_id, None, Some(true)).await?;
        diesel::sql_query(
          "UPDATE comment_actions SET voted_at = $3 WHERE person_id = $1 AND comment_id = $2",
        )
        .bind::<Integer, _>(person_id.0)
        .bind::<Integer, _>(target_id)
        .bind::<Timestamptz, _>(voted_at)
        .execute(&mut get_conn(inner_pool).await?)
        .await?;
        i64::from(target_id)
      };
      record_mapping(
        inner_pool,
        run_id,
        "like_actor",
        source_action_id,
        i64::from(person_id.0),
      )
      .await?;
      record_mapping(inner_pool, run_id, "like", source_action_id, target).await?;
      Ok(true)
    })
    .await
}

/// Import a bookmark and its source mapping atomically; many bookmarks may target one object.
pub async fn create_imported_bookmark(
  pool: &mut DbPool<'_>,
  run_id: i64,
  source_bookmark_id: &str,
  person_id: PersonId,
  target_id: i32,
  is_post: bool,
  saved_at: DateTime<Utc>,
) -> LemmyResult<bool> {
  let conn = &mut get_conn(pool).await?;
  conn
    .transaction::<bool, lemmy_utils::error::LemmyError, _>(async |conn| {
      let inner_pool = &mut conn.into();
      if read_mapping(inner_pool, run_id, "bookmark", source_bookmark_id)
        .await?
        .is_some()
      {
        return Ok(false);
      }
      if is_post {
        diesel::sql_query(
          "INSERT INTO post_actions (person_id, post_id, saved_at) VALUES ($1, $2, $3) \
           ON CONFLICT (person_id, post_id) DO UPDATE SET saved_at = EXCLUDED.saved_at",
        )
        .bind::<Integer, _>(person_id.0)
        .bind::<Integer, _>(target_id)
        .bind::<Timestamptz, _>(saved_at)
        .execute(&mut get_conn(inner_pool).await?)
        .await?;
      } else {
        diesel::sql_query(
          "INSERT INTO comment_actions (person_id, comment_id, saved_at) VALUES ($1, $2, $3) \
           ON CONFLICT (person_id, comment_id) DO UPDATE SET saved_at = EXCLUDED.saved_at",
        )
        .bind::<Integer, _>(person_id.0)
        .bind::<Integer, _>(target_id)
        .bind::<Timestamptz, _>(saved_at)
        .execute(&mut get_conn(inner_pool).await?)
        .await?;
      }
      record_mapping(
        inner_pool,
        run_id,
        "bookmark_actor",
        source_bookmark_id,
        i64::from(person_id.0),
      )
      .await?;
      record_mapping(
        inner_pool,
        run_id,
        "bookmark",
        source_bookmark_id,
        i64::from(target_id),
      )
      .await?;
      Ok(true)
    })
    .await
}

/// Change the lifecycle state of an import run. Completed runs cannot be reopened.
pub async fn set_run_status(pool: &mut DbPool<'_>, run_id: i64, status: &str) -> LemmyResult<bool> {
  if !matches!(status, "previewed" | "running" | "failed" | "completed") {
    return Err(LemmyErrorType::InvalidName.into());
  }
  let conn = &mut get_conn(pool).await?;
  #[derive(QueryableByName)]
  struct Updated {
    #[diesel(sql_type = BigInt)]
    id: i64,
  }
  diesel::sql_query(
    "UPDATE discourse_import_run SET status = $2, updated_at = now() \
     WHERE id = $1 AND (status <> 'completed' OR $2 = 'completed') RETURNING id",
  )
  .bind::<BigInt, _>(run_id)
  .bind::<Text, _>(status)
  .get_result::<Updated>(conn)
  .await
  .map(|updated| updated.id > 0)
  .map_err(Into::into)
}

/// Persist the operator-facing report as JSON in the durable run record.
pub async fn store_run_report(
  pool: &mut DbPool<'_>,
  run_id: i64,
  report: &serde_json::Value,
) -> LemmyResult<bool> {
  #[derive(QueryableByName)]
  struct Updated {
    #[diesel(sql_type = BigInt)]
    id: i64,
  }
  let conn = &mut get_conn(pool).await?;
  diesel::sql_query(
    "UPDATE discourse_import_run SET report = report || $2, updated_at = now() WHERE id = $1 RETURNING id",
  )
  .bind::<BigInt, _>(run_id)
  .bind::<diesel::sql_types::Jsonb, _>(report)
  .get_result::<Updated>(conn)
  .await
  .map(|updated| updated.id > 0)
  .map_err(Into::into)
}

/// Get or create the run identified by both its source bytes and target site.
pub async fn get_or_create_run(
  pool: &mut DbPool<'_>,
  site_id: LocalSiteId,
  fingerprint: &str,
  source_version: &str,
  schema_version: i64,
) -> LemmyResult<DiscourseImportRun> {
  if fingerprint.len() != 64 || !fingerprint.bytes().all(|byte| byte.is_ascii_hexdigit()) {
    return Err(LemmyErrorType::InvalidName.into());
  }
  let conn = &mut get_conn(pool).await?;
  let existing = diesel::sql_query(
    "SELECT id, status FROM discourse_import_run \
     WHERE local_site_id = $1 ORDER BY updated_at DESC, id DESC LIMIT 1",
  )
  .bind::<Integer, _>(site_id.0)
  .get_result::<DiscourseImportRun>(conn)
  .await
  .optional()?;

  if let Some(run) = existing {
    return Ok(run);
  }

  diesel::sql_query(
    "INSERT INTO discourse_import_run (local_site_id, source_fingerprint_sha256, source_version, source_schema_version) \
     VALUES ($1, lower($2), $3, $4) RETURNING id, status",
  )
  .bind::<Integer, _>(site_id.0)
  .bind::<Text, _>(fingerprint)
  .bind::<Text, _>(source_version)
  .bind::<BigInt, _>(schema_version)
  .get_result(conn)
  .await
  .map_err(Into::into)
}

/// Atomically advance a resumable phase cursor and cumulative count.
pub async fn update_phase(
  pool: &mut DbPool<'_>,
  run_id: i64,
  phase: &str,
  last_source_id: Option<&str>,
  status: &str,
  processed_count: i64,
) -> LemmyResult<()> {
  if !matches!(status, "pending" | "running" | "failed" | "completed") || processed_count < 0 {
    return Err(LemmyErrorType::InvalidName.into());
  }
  let conn = &mut get_conn(pool).await?;
  diesel::sql_query(
    "INSERT INTO discourse_import_phase (run_id, phase, last_source_id, status, processed_count) \
     VALUES ($1, $2, $3, $4, $5) ON CONFLICT (run_id, phase) DO UPDATE SET \
       last_source_id = EXCLUDED.last_source_id, status = EXCLUDED.status, \
       processed_count = EXCLUDED.processed_count, updated_at = now()",
  )
  .bind::<BigInt, _>(run_id)
  .bind::<Text, _>(phase)
  .bind::<diesel::sql_types::Nullable<Text>, _>(last_source_id)
  .bind::<Text, _>(status)
  .bind::<BigInt, _>(processed_count)
  .execute(conn)
  .await?;
  Ok(())
}

/// Persist a stable source-to-target mapping. Replays are accepted only when they agree.
pub async fn record_mapping(
  pool: &mut DbPool<'_>,
  run_id: i64,
  entity_type: &str,
  source_id: &str,
  target_id: i64,
) -> LemmyResult<()> {
  let conn = &mut get_conn(pool).await?;
  let affected = diesel::sql_query(
    "INSERT INTO discourse_import_mapping (run_id, entity_type, source_id, target_id) \
     VALUES ($1, $2, $3, $4) \
     ON CONFLICT (run_id, entity_type, source_id) DO UPDATE \
       SET target_id = EXCLUDED.target_id \
       WHERE discourse_import_mapping.target_id = EXCLUDED.target_id",
  )
  .bind::<BigInt, _>(run_id)
  .bind::<Text, _>(entity_type)
  .bind::<Text, _>(source_id)
  .bind::<BigInt, _>(target_id)
  .execute(conn)
  .await?;
  if affected == 0 {
    return Err(LemmyErrorType::Unknown(format!(
      "source mapping conflict for {entity_type} {source_id}: an existing mapping has a different target than {target_id}"
    ))
    .into());
  }
  Ok(())
}

/// Read an existing source mapping before resuming an entity phase.
pub async fn read_mapping(
  pool: &mut DbPool<'_>,
  run_id: i64,
  entity_type: &str,
  source_id: &str,
) -> LemmyResult<Option<i64>> {
  #[derive(QueryableByName)]
  struct Mapping {
    #[diesel(sql_type = BigInt)]
    target_id: i64,
  }
  let conn = &mut get_conn(pool).await?;
  diesel::sql_query(
    "SELECT target_id FROM discourse_import_mapping WHERE run_id = $1 AND entity_type = $2 AND source_id = $3",
  )
  .bind::<BigInt, _>(run_id)
  .bind::<Text, _>(entity_type)
  .bind::<Text, _>(source_id)
  .get_result::<Mapping>(conn)
  .await
  .optional()
  .map(|mapping| mapping.map(|row| row.target_id))
  .map_err(Into::into)
}
