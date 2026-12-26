use crate::{
  claims::Claims,
  context::LemmyContext,
  request::{
    delete_queued_image_alias, fetch_pictrs_proxied_image_details, purge_image_from_pictrs_url,
  },
};
use activitypub_federation::config::Data;
use actix_web::{
  HttpRequest,
  cookie_0_18::{Cookie, SameSite, time::Duration as CookieDuration},
  http::header::Header,
};
use actix_web_httpauth::headers::authorization::{Authorization, Bearer};
use chrono::{DateTime, Days, Local, TimeZone, Utc};
use diesel::{ExpressionMethods, OptionalExtension, QueryDsl};
use diesel_async::{AsyncPgConnection, RunQueryDsl};
use enum_map::{EnumMap, enum_map};
use lemmy_db_schema::{
  impls::presence::community_site_exists,
  source::{
    comment::{Comment, CommentActions, CommentLikeForm},
    community::{Community, CommunityActions, CommunityUpdateForm},
    community_ban::CommunityBan,
    community_tag::{CommunityTag, PostCommunityTag},
    images::{ImageDetails, RemoteImage},
    instance::InstanceActions,
    local_site::LocalSite,
    local_site_rate_limit::LocalSiteRateLimit,
    local_site_url_blocklist::LocalSiteUrlBlocklist,
    local_user::LocalUser,
    login_token::LoginToken,
    media::MediaReference,
    modlog::{Modlog, ModlogInsertForm},
    oauth_account::OAuthAccount,
    person::{Person, PersonUpdateForm},
    post::{Post, PostActions, PostLikeForm, PostReadCommentsForm},
    private_message::PrivateMessage,
    registration_application::RegistrationApplication,
    site::Site,
  },
  traits::Likeable,
};
use lemmy_db_schema_file::{
  InstanceId, PersonId,
  enums::{
    CommentSortType, CommunityFollowerState, ImageMode, ListingType, PostSortType,
    RegistrationMode, VoteSettings,
  },
  newtypes::{
    CommunityId, CommunityTagId, LocalSiteId, LocalUserId, ModlogId, PostId, PostOrCommentId,
  },
};
use lemmy_db_views_community_follower_approval::PendingFollowerView;
use lemmy_db_views_community_moderator::{CommunityModeratorView, CommunityPersonBanView};
use lemmy_db_views_local_image::LocalImageView;
use lemmy_db_views_local_user::LocalUserView;
use lemmy_db_views_site::SiteView;
use lemmy_diesel_utils::{
  connection::{DbPool, get_conn},
  dburl::DbUrl,
  sensitive::SensitiveString,
  traits::Crud,
};
pub use lemmy_utils::utils::validation::password_length_check;
use lemmy_utils::{
  CACHE_DURATION_LONG, MAX_COMMENT_DEPTH_LIMIT, cache_duration,
  error::{
    LemmyError, LemmyErrorExt, LemmyErrorExt2, LemmyErrorType, LemmyResult, UntranslatedError,
  },
  rate_limit::{ActionType, BucketConfig},
  spawn_try_task,
  utils::{
    markdown::{
      code_links::clean_urls_skip_code_links, image_links::markdown_rewrite_image_links,
      markdown_check_for_blocked_urls, normalize_bbcode,
    },
    slurs::remove_slurs,
    validation::build_and_check_regex,
  },
};
use moka::future::Cache;
use regex::{Regex, RegexSet, escape};
use std::{
  collections::HashSet,
  net::{IpAddr, SocketAddr},
  str::FromStr,
  sync::LazyLock,
};
use tokio::task::spawn_blocking;
use totp_rs::{Secret, Totp};
use url::{ParseError, Url};
use urlencoding::encode;

pub const AUTH_COOKIE_NAME: &str = "jwt";

pub fn auth_cookie(token: &str, secure: bool, stay_logged_in: bool) -> Cookie<'static> {
  let max_age = if stay_logged_in {
    CookieDuration::days(3650)
  } else {
    CookieDuration::days(7)
  };
  Cookie::build((AUTH_COOKIE_NAME, token.to_string()))
    .path("/")
    .http_only(true)
    .same_site(SameSite::Lax)
    .secure(secure)
    .max_age(max_age)
    .build()
}

pub fn remove_auth_cookie(secure: bool) -> Cookie<'static> {
  Cookie::build((AUTH_COOKIE_NAME, ""))
    .path("/")
    .http_only(true)
    .same_site(SameSite::Lax)
    .secure(secure)
    .max_age(CookieDuration::ZERO)
    .build()
}

pub async fn is_mod_or_admin(
  pool: &mut DbPool<'_>,
  local_user_view: &LocalUserView,
  community_id: CommunityId,
) -> LemmyResult<()> {
  check_local_user_banned_or_deleted(local_user_view)?;
  let is_mod = CommunityModeratorView::check_is_community_moderator(
    pool,
    community_id,
    local_user_view.person.id,
  )
  .await
  .is_ok();

  if is_mod || local_user_view.local_user.admin {
    Ok(())
  } else {
    Err(LemmyErrorType::NotAModOrAdmin.into())
  }
}

pub async fn is_mod_or_admin_opt(
  pool: &mut DbPool<'_>,
  local_user_view: Option<&LocalUserView>,
  community_id: Option<CommunityId>,
) -> LemmyResult<()> {
  if let Some(local_user_view) = local_user_view {
    if let Some(community_id) = community_id {
      is_mod_or_admin(pool, local_user_view, community_id).await
    } else {
      is_admin(local_user_view)
    }
  } else {
    Err(LemmyErrorType::NotAModOrAdmin.into())
  }
}

/// Check that a person is either a mod of any community, or an admin
///
/// Should only be used for read operations
pub async fn check_community_mod_of_any_or_admin_action(
  local_user_view: &LocalUserView,
  pool: &mut DbPool<'_>,
) -> LemmyResult<()> {
  let person = &local_user_view.person;

  check_local_user_banned_or_deleted(local_user_view)?;
  let is_mod_of_any = CommunityModeratorView::is_community_moderator_of_any(pool, person.id)
    .await
    .is_ok();

  if is_mod_of_any || local_user_view.local_user.admin {
    Ok(())
  } else {
    Err(LemmyErrorType::NotAModOrAdmin.into())
  }
}

pub fn is_admin(local_user_view: &LocalUserView) -> LemmyResult<()> {
  check_local_user_banned_or_deleted(local_user_view)?;
  if !local_user_view.local_user.admin {
    Err(LemmyErrorType::NotAnAdmin.into())
  } else {
    Ok(())
  }
}

pub fn is_top_mod(
  local_user_view: &LocalUserView,
  community_mods: &[CommunityModeratorView],
) -> LemmyResult<()> {
  check_local_user_banned_or_deleted(local_user_view)?;
  is_top_mod_person(&local_user_view.person, community_mods)
}

pub fn is_top_mod_person(
  person: &Person,
  community_mods: &[CommunityModeratorView],
) -> LemmyResult<()> {
  if person.id
    != community_mods
      .first()
      .map(|cm| cm.moderator.id)
      .unwrap_or(PersonId(0))
  {
    Err(LemmyErrorType::NotTopMod.into())
  } else {
    Ok(())
  }
}

async fn lock_local_user_row(conn: &mut AsyncPgConnection, local_user_id: LocalUserId) -> LemmyResult<()> {
  use lemmy_db_schema_file::schema::local_user;
  local_user::table
    .filter(local_user::id.eq(local_user_id))
    .select(local_user::id)
    .for_update()
    .first::<LocalUserId>(conn)
    .await
    .with_lemmy_type(LemmyErrorType::NotFound)?;
  Ok(())
}

/// Lock the given local-user rows in a stable order before an authorization decision so admin
/// role changes cannot race with community permission checks.
pub async fn lock_local_user_rows(
  conn: &mut AsyncPgConnection,
  mut local_user_ids: Vec<LocalUserId>,
) -> LemmyResult<()> {
  local_user_ids.sort_unstable_by_key(|id| id.0);
  local_user_ids.dedup();
  for local_user_id in local_user_ids {
    lock_local_user_row(conn, local_user_id).await?;
  }
  Ok(())
}

pub async fn read_locked_local_user_view(
  conn: &mut AsyncPgConnection,
  local_user_id: LocalUserId,
) -> LemmyResult<LocalUserView> {
  lock_local_user_row(conn, local_user_id).await?;
  LocalUserView::read(&mut conn.into(), local_user_id).await
}

/// Lock the local user row belonging to a person on the given site, if one exists.
pub async fn lock_local_user_by_person(
  pool: &mut DbPool<'_>,
  person_id: PersonId,
  local_site_id: LocalSiteId,
) -> LemmyResult<Option<LocalUserView>> {
  use lemmy_db_schema_file::schema::local_user;
  let conn = &mut get_conn(pool).await?;
  let local_user_id = local_user::table
    .filter(local_user::person_id.eq(person_id))
    .filter(local_user::local_site_id.eq(local_site_id))
    .select(local_user::id)
    .first::<LocalUserId>(conn)
    .await
    .optional()?;
  let Some(local_user_id) = local_user_id else {
    return Ok(None);
  };
  lock_local_user_row(conn, local_user_id).await?;
  Ok(Some(LocalUserView::read(&mut conn.into(), local_user_id).await?))
}

/// Updates the read comment count for a post. Usually done when reading or creating a new comment.
pub async fn update_read_comments(
  person_id: PersonId,
  post_id: PostId,
  read_comments: i32,
  pool: &mut DbPool<'_>,
) -> LemmyResult<()> {
  let person_post_agg_form = PostReadCommentsForm::new(post_id, person_id, read_comments);
  PostActions::update_read_comments(pool, &person_post_agg_form).await?;

  Ok(())
}

pub fn check_local_user_banned_or_deleted(local_user_view: &LocalUserView) -> LemmyResult<()> {
  // Check for a site ban
  if local_user_view.banned {
    return Err(LemmyErrorType::SiteBan.into());
  }
  check_local_user_deleted(local_user_view)
}

/// Check for account deletion
pub fn check_local_user_deleted(local_user_view: &LocalUserView) -> LemmyResult<()> {
  if local_user_view.person.deleted {
    Err(LemmyErrorType::Deleted.into())
  } else {
    Ok(())
  }
}

/// Check if the user's email is verified if email verification is turned on
/// However, skip checking verification if the user is an admin
pub fn check_email_verified(
  local_user_view: &LocalUserView,
  site_view: &SiteView,
) -> LemmyResult<()> {
  if !local_user_view.local_user.admin
    && site_view.local_site.email_verification_required
    && !local_user_view.local_user.email_verified
  {
    return Err(LemmyErrorType::EmailNotVerified.into());
  }
  Ok(())
}

/// Verify a user's password against the stored hash, and return an error if it is incorrect.
pub async fn check_password_correct(
  local_user_view: &LocalUserView,
  password: SensitiveString,
) -> LemmyResult<()> {
  if let Some(password_encrypted) = local_user_view.local_user.password_encrypted.clone() {
    let stored_hash = password_encrypted.into_inner();
    let valid = spawn_blocking(move || {
      lemmy_db_schema::impls::password::verify_password(&password, &stored_hash)
    })
    .await?;
    if !valid {
      return Err(LemmyErrorType::IncorrectLogin.into());
    }
  }
  Ok(())
}

pub fn generate_totp_2fa_secret() -> String {
  Secret::generate().to_string()
}

/// Check the given TOTP token against the user's secret, if they have 2FA enabled.
pub fn check_totp_2fa_valid(
  local_user_view: &LocalUserView,
  totp_token: &Option<String>,
  site_name: &str,
) -> LemmyResult<()> {
  // Throw an error if their token is missing
  let token = totp_token
    .as_deref()
    .ok_or(LemmyErrorType::MissingTotpToken)?;
  let secret = local_user_view
    .local_user
    .totp_2fa_secret
    .as_deref()
    .ok_or(LemmyErrorType::MissingTotpSecret)?;

  let totp = build_totp_2fa(site_name, &local_user_view.person.name, secret)?;

  let check_passed = totp.check_current(token).is_some();
  if !check_passed {
    return Err(LemmyErrorType::IncorrectTotpToken.into());
  }

  Ok(())
}

pub fn build_totp_2fa(hostname: &str, username: &str, secret: &str) -> LemmyResult<Totp> {
  let sec = Secret::new(secret.as_bytes().into());
  let sec_bytes = sec.as_bytes();

  totp_rs::Builder::new()
    .with_secret(sec_bytes)
    .with_issuer(Some(hostname.to_string()))
    .with_account_name(username.to_string())
    .build()
    .with_lemmy_type(LemmyErrorType::CouldntGenerateTotp)
}

pub async fn check_registration_application(
  local_user_view: &LocalUserView,
  local_site: &LocalSite,
  pool: &mut DbPool<'_>,
) -> LemmyResult<()> {
  if (local_site.registration_mode == RegistrationMode::RequireApplication
    || local_site.registration_mode == RegistrationMode::Closed)
    && !local_user_view.local_user.accepted_application
    && !local_user_view.local_user.admin
  {
    // Fetch the registration application. If no admin id is present its still pending. Otherwise it
    // was processed (either accepted or denied).
    let local_user_id = local_user_view.local_user.id;
    let registration = RegistrationApplication::find_by_local_user_id(pool, local_user_id).await?;
    if registration.admin_id.is_some() {
      return Err(
        LemmyErrorType::RegistrationDenied(registration.deny_reason.unwrap_or_default()).into(),
      );
    } else {
      return Err(LemmyErrorType::RegistrationApplicationIsPending.into());
    }
  }
  Ok(())
}

/// Checks that a normal user action (eg posting or voting) is allowed in a given community.
///
/// In particular it checks that neither the user nor community are banned or deleted, and that
/// the user isn't banned.
pub async fn check_community_user_action(
  local_user_view: &LocalUserView,
  community: &Community,
  pool: &mut DbPool<'_>,
) -> LemmyResult<()> {
  check_local_user_banned_or_deleted(local_user_view)?;
  if !community_site_exists(pool, local_user_view.local_user.local_site_id, community.id).await? {
    return Err(LemmyErrorType::NotFound.into());
  }
  check_community_not_banned(pool, local_user_view.local_user.local_site_id, community.id).await?;
  check_community_deleted_removed(community)?;
  CommunityPersonBanView::check(pool, local_user_view.person.id, community.id).await?;
  PendingFollowerView::check_private_community_action(pool, local_user_view.person.id, community)
    .await?;
  InstanceActions::check_ban(pool, local_user_view.person.id, community.instance_id).await?;
  Ok(())
}

pub fn check_community_deleted_removed(community: &Community) -> LemmyResult<()> {
  if community.deleted || community.removed {
    return Err(LemmyErrorType::Deleted.into());
  }
  Ok(())
}

/// Rejects an action on a community banned for the acting site.
pub async fn check_community_not_banned(
  pool: &mut DbPool<'_>,
  local_site_id: LocalSiteId,
  community_id: CommunityId,
) -> LemmyResult<()> {
  if CommunityBan::is_banned_for_site(pool, local_site_id, community_id).await? {
    return Err(LemmyErrorType::CommunityIsBlocked.into());
  }
  Ok(())
}

/// Check that the given user can perform a mod action in the community.
///
/// In particular it checks that they're an admin or mod, wasn't banned and the community isn't
/// removed/deleted.
pub async fn check_community_mod_action(
  local_user_view: &LocalUserView,
  community: &Community,
  allow_deleted: bool,
  pool: &mut DbPool<'_>,
) -> LemmyResult<()> {
  check_local_user_banned_or_deleted(local_user_view)?;
  check_community_not_banned(pool, local_user_view.local_user.local_site_id, community.id).await?;
  is_mod_or_admin(pool, local_user_view, community.id).await?;
  if !local_user_view.local_user.admin {
    CommunityPersonBanView::check(pool, local_user_view.person.id, community.id).await?;
    InstanceActions::check_ban(pool, local_user_view.person.id, community.instance_id).await?;
  }

  // it must be possible to restore deleted community
  if !allow_deleted {
    check_community_deleted_removed(community)?;
  }
  Ok(())
}

/// Authorizes changes to shared community state, which affect every site that sees it.
pub async fn check_community_shared_action(
  local_user_view: &LocalUserView,
  community: &Community,
  allow_deleted: bool,
  pool: &mut DbPool<'_>,
) -> LemmyResult<()> {
  check_community_mod_action(local_user_view, community, allow_deleted, pool).await?;
  if community.origin_local_site_id != Some(local_user_view.local_user.local_site_id) {
    CommunityModeratorView::check_is_community_moderator(
      pool,
      community.id,
      local_user_view.person.id,
    )
    .await
    .map_err(|_| LemmyErrorType::NotAModOrAdmin)?;
  }
  Ok(())
}

/// Authorizes actions on site-owned or explicitly moderated shared community state.
pub async fn check_community_global_mod_action(
  local_user_view: &LocalUserView,
  community: &Community,
  allow_deleted: bool,
  pool: &mut DbPool<'_>,
) -> LemmyResult<()> {
  check_community_shared_action(local_user_view, community, allow_deleted, pool).await
}

/// Authorizes a site administrator action limited to the current site.
pub async fn check_site_local_community_admin_action(
  local_user_view: &LocalUserView,
  community: &Community,
  pool: &mut DbPool<'_>,
) -> LemmyResult<()> {
  is_admin(local_user_view)?;
  let local_site_id = local_user_view.local_user.local_site_id;
  check_community_not_banned(pool, local_site_id, community.id).await?;
  if !community_site_exists(pool, local_site_id, community.id).await? {
    return Err(LemmyErrorType::NotFound.into());
  }
  Ok(())
}

/// Don't allow creating reports for removed / deleted posts
pub fn check_post_deleted_or_removed(post: &Post) -> LemmyResult<()> {
  if post.deleted || post.removed {
    Err(LemmyErrorType::Deleted.into())
  } else {
    Ok(())
  }
}

pub fn check_comment_deleted_or_removed(comment: &Comment) -> LemmyResult<()> {
  if comment.deleted || comment.removed {
    Err(LemmyErrorType::Deleted.into())
  } else {
    Ok(())
  }
}

/// Checks whether a vote is allowed according to the community's vote settings.
/// If the vote isn't allowed, any previous vote on the item is removed and an error is returned.
pub async fn check_vote_settings(
  vote: Option<bool>,
  post_or_comment_id: PostOrCommentId,
  community: &Community,
  person: &Person,
  pool: &mut DbPool<'_>,
) -> LemmyResult<()> {
  // Vote removal with None is always allowed
  let Some(is_upvote) = vote else {
    return Ok(());
  };

  let (downvote_mode, upvote_mode) = match post_or_comment_id {
    PostOrCommentId::Post(_) => (community.post_downvotes, community.post_upvotes),
    PostOrCommentId::Comment(_) => (community.comment_downvotes, community.comment_upvotes),
  };

  let mut vote_allowed = async |vote_mode: VoteSettings| {
    Ok::<bool, LemmyError>(match vote_mode {
      VoteSettings::All => true,
      VoteSettings::Local => person.local,
      VoteSettings::Subscribed => {
        let actions = CommunityActions::read(pool, community.id, person.id).await?;
        actions.followed_at.is_some()
          && actions.follow_state == Some(CommunityFollowerState::Accepted)
      }
      VoteSettings::Disable => false,
    })
  };
  let allowed = if is_upvote {
    vote_allowed(upvote_mode).await?
  } else {
    vote_allowed(downvote_mode).await?
  };

  // Undo previous vote for item if new vote fails
  if !allowed {
    match post_or_comment_id {
      PostOrCommentId::Post(post_id) => {
        let form = PostLikeForm::new(post_id, person.id, None);
        PostActions::like(pool, &form).await?;
      }
      PostOrCommentId::Comment(comment_id) => {
        let form = CommentLikeForm::new(comment_id, person.id, None);
        CommentActions::like(pool, &form).await?;
      }
    };
    return Err(UntranslatedError::VoteNotAllowed.into());
  }
  Ok(())
}

/// Dont allow bots to do certain actions, like voting
pub fn check_bot_account(person: &Person) -> LemmyResult<()> {
  if person.bot_account {
    Err(LemmyErrorType::InvalidBotAction.into())
  } else {
    Ok(())
  }
}

pub fn check_private_instance(
  local_user_view: &Option<LocalUserView>,
  local_site: &LocalSite,
) -> LemmyResult<()> {
  if local_user_view.is_none() && local_site.private_instance {
    Err(LemmyErrorType::InstanceIsPrivate.into())
  } else {
    Ok(())
  }
}

/// If private messages are disabled, dont allow them to be sent / received
pub fn check_private_messages_enabled(local_user_view: &LocalUserView) -> Result<(), LemmyError> {
  if !local_user_view.local_user.private_messages_enabled {
    Err(LemmyErrorType::CouldntCreate.into())
  } else {
    Ok(())
  }
}

/// Checks for a honeypot. If this field is filled, fail the rest of the function
pub fn honeypot_check(honeypot: &Option<String>) -> LemmyResult<()> {
  if honeypot.is_some() && honeypot != &Some(String::new()) {
    Err(LemmyErrorType::HoneypotFailed.into())
  } else {
    Ok(())
  }
}

pub fn local_site_rate_limit_to_rate_limit_config(
  l: &LocalSiteRateLimit,
) -> EnumMap<ActionType, BucketConfig> {
  enum_map! {
    ActionType::Message => (l.message_max_requests, l.message_interval_seconds),
    ActionType::Post => (l.post_max_requests, l.post_interval_seconds),
    ActionType::Register => (l.register_max_requests, l.register_interval_seconds),
    ActionType::Image => (l.image_max_requests, l.image_interval_seconds),
    ActionType::Comment => (l.comment_max_requests, l.comment_interval_seconds),
    ActionType::Search => (l.search_max_requests, l.search_interval_seconds),
    ActionType::ImportUserSettings => (l.import_user_settings_max_requests, l.import_user_settings_interval_seconds),
    ActionType::ResendVerificationEmail => (l.resend_verification_email_max_requests, l.resend_verification_email_interval_seconds),
    ActionType::InstallationMessage => (120, 60),
    ActionType::InstallationLogin => (10, 900),
  }
  .map(|_key, (max_requests, interval)| BucketConfig {
    max_requests: u32::try_from(max_requests).unwrap_or(0),
    interval: u32::try_from(interval).unwrap_or(0),
  })
}

pub async fn slur_regex(context: &LemmyContext) -> LemmyResult<Regex> {
  static CACHE: LazyLock<Cache<LocalSiteId, Regex>> = LazyLock::new(|| {
    Cache::builder()
      .max_capacity(100)
      .time_to_live(cache_duration(CACHE_DURATION_LONG))
      .build()
  });
  let local_site = match context.tenant() {
    Some(tenant) => tenant.local_site().clone(),
    None => {
      SiteView::read_by_hostname(&mut context.pool(), context.hostname())
        .await?
        .local_site
    }
  };
  if let Some(regex) = CACHE.get(&local_site.id).await {
    return Ok(regex);
  }
  let regex = build_and_check_regex(local_site.slur_filter_regex.as_deref())?;
  CACHE.insert(local_site.id, regex.clone()).await;
  Ok(regex)
}

pub async fn get_url_blocklist(context: &LemmyContext) -> LemmyResult<RegexSet> {
  static URL_BLOCKLIST: LazyLock<Cache<LocalSiteId, RegexSet>> = LazyLock::new(|| {
    Cache::builder()
      .max_capacity(100)
      .time_to_live(cache_duration(CACHE_DURATION_LONG))
      .build()
  });

  let local_site = match context.tenant() {
    Some(tenant) => tenant.local_site().clone(),
    None => {
      SiteView::read_by_hostname(&mut context.pool(), context.hostname())
        .await?
        .local_site
    }
  };
  if let Some(set) = URL_BLOCKLIST.get(&local_site.id).await {
    return Ok(set);
  }
  let urls = LocalSiteUrlBlocklist::get_all(&mut context.pool(), local_site.id).await?;

  // The urls are already validated on saving, so just escape them.
  // If this regex creation changes it must be synced with
  // lemmy_utils::utils::markdown::create_url_blocklist_test_regex_set.
  let regexes = urls.iter().map(|url| format!(r"\b{}\b", escape(&url.url)));

  let set = RegexSet::new(regexes)?;
  URL_BLOCKLIST.insert(local_site.id, set.clone()).await;
  Ok(set)
}

// `local_site` is optional so that tests work easily
pub fn check_nsfw_allowed(nsfw: Option<bool>, local_site: Option<&LocalSite>) -> LemmyResult<()> {
  let is_nsfw = nsfw.unwrap_or_default();
  let nsfw_disallowed = local_site.is_some_and(|s| s.nsfw_content_disallowed);

  if nsfw_disallowed && is_nsfw {
    return Err(LemmyErrorType::NsfwNotAllowed.into());
  }

  Ok(())
}

/// Read the site for an ap_id.
///
/// Used for GetCommunityResponse and GetPersonDetails
pub async fn read_site_for_actor(
  ap_id: DbUrl,
  context: &LemmyContext,
) -> LemmyResult<Option<Site>> {
  let site_id = Site::instance_ap_id_from_url(ap_id.clone().into());
  let site = Site::read_from_apub_id(&mut context.pool(), &site_id.into()).await?;
  Ok(site)
}

pub async fn purge_post_images(
  url: Option<DbUrl>,
  thumbnail_url: Option<DbUrl>,
  context: &Data<LemmyContext>,
) {
  if let Some(url) = url {
    purge_image_from_pictrs_url(&url, context).await.ok();
  }
  if let Some(thumbnail_url) = thumbnail_url {
    purge_image_from_pictrs_url(&thumbnail_url, context)
      .await
      .ok();
  }
}

/// Delete local images attributed to a person
fn delete_local_user_images(person_id: PersonId, site_id: LocalSiteId, context: &LemmyContext) {
  let context_ = context.clone();
  spawn_try_task(async move {
    let pictrs_uploads =
      LocalImageView::get_all_by_person_id_and_site(&mut context_.pool(), person_id, site_id)
        .await?;

    for upload in pictrs_uploads {
      let alias = &upload.local_image.pictrs_alias;
      if MediaReference::delete_for_site_and_user(&mut context_.pool(), alias, site_id, person_id)
        .await?
      {
        delete_queued_image_alias(alias, &context_).await.ok();
      }
    }
    Ok(())
  });
}

/// Removes or restores user data.
pub async fn remove_or_restore_user_data(
  mod_person_id: PersonId,
  banned_person_id: PersonId,
  removed: bool,
  reason: &str,
  bulk_action_parent_id: ModlogId,
  local_site_id: Option<LocalSiteId>,
  context: &LemmyContext,
) -> LemmyResult<()> {
  let pool = &mut context.pool();
  let image_site_id = local_site_id.or_else(|| {
    context
      .site_view()
      .ok()
      .map(|site_view| site_view.local_site.id)
  });

  // These actions are only possible when removing, not restoring
  if removed {
    if let Some(site_id) = image_site_id {
      delete_local_user_images(banned_person_id, site_id, context);
    }

    // Update the fields to None
    Person::update(
      pool,
      banned_person_id,
      &PersonUpdateForm {
        avatar: Some(None),
        banner: Some(None),
        bio: Some(None),
        ..Default::default()
      },
    )
    .await?;

    // Communities
    // Remove all communities where they're the top mod
    // for now, remove the communities manually
    let first_mod_communities = CommunityModeratorView::get_community_first_mods(pool).await?;

    // Filter to only this banned users top communities
    let banned_user_first_communities: Vec<CommunityModeratorView> = first_mod_communities
      .into_iter()
      .filter(|fmc| {
        fmc.moderator.id == banned_person_id
          && local_site_id.map_or(true, |site| {
            fmc.community.origin_local_site_id == Some(site)
          })
      })
      .collect();

    for first_mod_community in banned_user_first_communities {
      let community_id = first_mod_community.community.id;
      Community::update(
        pool,
        community_id,
        &CommunityUpdateForm {
          removed: Some(removed),
          ..Default::default()
        },
      )
      .await?;

      // Update the fields to None
      Community::update(
        pool,
        community_id,
        &CommunityUpdateForm {
          icon: Some(None),
          banner: Some(None),
          ..Default::default()
        },
      )
      .await?;
    }

    // Remove post and comment votes
    if let Some(site_id) = local_site_id {
      PostActions::remove_all_likes_in_site(pool, banned_person_id, site_id).await?;
      CommentActions::remove_all_likes_in_site(pool, banned_person_id, site_id).await?;
    } else {
      PostActions::remove_all_likes(pool, banned_person_id).await?;
      CommentActions::remove_all_likes(pool, banned_person_id).await?;
    }
  }

  // Posts
  let removed_or_restored_posts = if let Some(site_id) = local_site_id {
    Post::update_removed_for_creator_in_site(pool, banned_person_id, site_id, removed).await?
  } else {
    Post::update_removed_for_creator(pool, banned_person_id, removed).await?
  };
  create_modlog_entries_for_removed_or_restored_posts(
    pool,
    mod_person_id,
    &removed_or_restored_posts,
    removed,
    reason,
    bulk_action_parent_id,
  )
  .await?;

  // Comments
  let removed_or_restored_comments = if let Some(site_id) = local_site_id {
    Comment::update_removed_for_creator_in_site(pool, banned_person_id, site_id, removed).await?
  } else {
    Comment::update_removed_for_creator(pool, banned_person_id, removed).await?
  };
  create_modlog_entries_for_removed_or_restored_comments(
    pool,
    mod_person_id,
    &removed_or_restored_comments,
    removed,
    reason,
    bulk_action_parent_id,
  )
  .await?;

  // Private messages
  if let Some(site_id) = local_site_id {
    PrivateMessage::update_removed_for_creator_in_site(pool, banned_person_id, site_id, removed)
      .await?;
  } else {
    PrivateMessage::update_removed_for_creator(pool, banned_person_id, removed).await?;
  }

  Ok(())
}

async fn create_modlog_entries_for_removed_or_restored_posts(
  pool: &mut DbPool<'_>,
  mod_person_id: PersonId,
  posts: &[Post],
  removed: bool,
  reason: &str,
  bulk_action_parent_id: ModlogId,
) -> LemmyResult<()> {
  // Build the forms
  let forms: Vec<_> = posts
    .iter()
    .map(|post| {
      ModlogInsertForm::mod_remove_post(
        mod_person_id,
        post,
        removed,
        reason,
        Some(bulk_action_parent_id),
      )
    })
    .collect();

  Modlog::create(pool, &forms).await?;

  Ok(())
}

async fn create_modlog_entries_for_removed_or_restored_comments(
  pool: &mut DbPool<'_>,
  mod_person_id: PersonId,
  comments: &[Comment],
  removed: bool,
  reason: &str,
  bulk_action_parent_id: ModlogId,
) -> LemmyResult<()> {
  let mut forms: Vec<ModlogInsertForm> = Vec::new();

  for comment in comments {
    // This is extremely unfortunate, but since the comment table doesn't have community id,
    // you need to query the post table to get each of them, as they could be in any community
    let community_id = Post::read(pool, comment.post_id).await?.community_id;
    let form = ModlogInsertForm::mod_remove_comment(
      mod_person_id,
      comment,
      community_id,
      removed,
      reason,
      Some(bulk_action_parent_id),
    );
    forms.push(form);
  }

  Modlog::create(pool, &forms).await?;

  Ok(())
}

async fn create_modlog_entries_for_removed_or_restored_comments_in_community(
  pool: &mut DbPool<'_>,
  mod_person_id: PersonId,
  comments: &[Comment],
  community_id: CommunityId,
  removed: bool,
  reason: &str,
  bulk_action_parent_id: ModlogId,
) -> LemmyResult<()> {
  // Build the forms
  let forms: Vec<_> = comments
    .iter()
    .map(|comment| {
      ModlogInsertForm::mod_remove_comment(
        mod_person_id,
        comment,
        community_id,
        removed,
        reason,
        Some(bulk_action_parent_id),
      )
    })
    .collect();

  Modlog::create(pool, &forms).await?;

  Ok(())
}

pub async fn remove_or_restore_user_data_in_community(
  community_id: CommunityId,
  mod_person_id: PersonId,
  banned_person_id: PersonId,
  remove: bool,
  reason: &str,
  bulk_action_parent_id: ModlogId,
  pool: &mut DbPool<'_>,
) -> LemmyResult<()> {
  // These actions are only possible when removing, not restoring
  if remove {
    // Remove post and comment votes
    PostActions::remove_likes_in_community(pool, banned_person_id, community_id).await?;
    CommentActions::remove_likes_in_community(pool, banned_person_id, community_id).await?;
  }

  // Posts
  let posts =
    Post::update_removed_for_creator_and_community(pool, banned_person_id, community_id, remove)
      .await?;

  create_modlog_entries_for_removed_or_restored_posts(
    pool,
    mod_person_id,
    &posts,
    remove,
    reason,
    bulk_action_parent_id,
  )
  .await?;

  // Comments
  let removed_comments =
    Comment::update_removed_for_creator_and_community(pool, banned_person_id, community_id, remove)
      .await?;

  create_modlog_entries_for_removed_or_restored_comments_in_community(
    pool,
    mod_person_id,
    &removed_comments,
    community_id,
    remove,
    reason,
    bulk_action_parent_id,
  )
  .await?;

  Ok(())
}

pub async fn purge_user_account(
  person_id: PersonId,
  local_instance_id: InstanceId,
  site_id: LocalSiteId,
  context: &LemmyContext,
) -> LemmyResult<()> {
  let pool = &mut context.pool();

  // Delete their local images, if they're a local user
  // No need to update avatar and banner, those are handled in Person::delete_account
  delete_local_user_images(person_id, site_id, context);

  // Comments
  Comment::permadelete_for_creator(pool, person_id, site_id)
    .await
    .with_lemmy_type(LemmyErrorType::CouldntUpdate)?;

  // Posts
  Post::permadelete_for_creator(pool, person_id, site_id)
    .await
    .with_lemmy_type(LemmyErrorType::CouldntUpdate)?;

  // Leave communities they mod
  CommunityActions::leave_mod_team_for_communities_in_site(pool, person_id, site_id).await?;

  // Delete the oauth accounts linked to the local user
  if let Ok(local_user) = LocalUserView::read_person_for_site(pool, person_id, site_id).await {
    OAuthAccount::delete_user_accounts(pool, local_user.local_user.id).await?;
    LoginToken::invalidate_all(pool, local_user.local_user.id).await?;
  }

  Person::delete_account(pool, person_id, local_instance_id, site_id).await?;

  Ok(())
}

pub fn generate_followers_url(ap_id: &DbUrl) -> Result<DbUrl, ParseError> {
  Ok(Url::parse(&format!("{ap_id}/followers"))?.into())
}

pub fn generate_inbox_url(protocol_and_hostname: &str) -> LemmyResult<DbUrl> {
  let url = format!("{protocol_and_hostname}/inbox");
  Ok(Url::parse(&url)?.into())
}

pub fn generate_outbox_url(ap_id: &DbUrl) -> Result<DbUrl, ParseError> {
  Ok(Url::parse(&format!("{ap_id}/outbox"))?.into())
}

pub fn generate_featured_url(ap_id: &DbUrl) -> Result<DbUrl, ParseError> {
  Ok(Url::parse(&format!("{ap_id}/featured"))?.into())
}

pub fn generate_moderators_url(community_id: &DbUrl) -> LemmyResult<DbUrl> {
  Ok(Url::parse(&format!("{community_id}/moderators"))?.into())
}

/// Ensure that ban/block expiry is in valid range. If its in past, throw error. If its more
/// than 10 years in future, convert to permanent ban. Otherwise return the same value.
pub fn check_expire_time(expires_unix_opt: Option<i64>) -> LemmyResult<Option<DateTime<Utc>>> {
  if let Some(expires_unix) = expires_unix_opt {
    let expires = Utc
      .timestamp_opt(expires_unix, 0)
      .single()
      .ok_or(LemmyErrorType::InvalidUnixTime)?;

    limit_expire_time(expires)
  } else {
    Ok(None)
  }
}

fn limit_expire_time(expires: DateTime<Utc>) -> LemmyResult<Option<DateTime<Utc>>> {
  const MAX_BAN_TERM: Days = Days::new(10 * 365);

  if expires < Local::now() {
    Err(LemmyErrorType::BanExpirationInPast.into())
  } else if expires > Local::now() + MAX_BAN_TERM {
    Ok(None)
  } else {
    Ok(Some(expires))
  }
}

pub fn check_conflicting_like_filters(
  liked_only: Option<bool>,
  disliked_only: Option<bool>,
) -> LemmyResult<()> {
  if liked_only.unwrap_or_default() && disliked_only.unwrap_or_default() {
    Err(LemmyErrorType::ContradictingFilters.into())
  } else {
    Ok(())
  }
}

pub async fn process_markdown(
  text: &str,
  slur_regex: &Regex,
  url_blocklist: &RegexSet,
  local_site: &LocalSite,
  context: &Data<LemmyContext>,
) -> LemmyResult<String> {
  let text = process_markdown_text(text, slur_regex, url_blocklist)?;

  if local_site.image_mode == ImageMode::ProxyAllImages {
    let (text, links) =
      markdown_rewrite_image_links(text, context.hostname(), &context.protocol_and_hostname());

    // Validate the IPs for the links before inserting to the remote image table to prevent SSRF.
    for link in &links {
      context.is_valid_ip(link).await?;
    }
    RemoteImage::create(&mut context.pool(), links.clone()).await?;

    // Create images and image detail rows
    for link in links {
      // Insert image details for the remote image
      let details_res = fetch_pictrs_proxied_image_details(&link, context).await;
      if let Ok(details) = details_res {
        let details_form = details.build_image_details_form(&link, Some(link.to_string()));
        ImageDetails::create(&mut context.pool(), &details_form).await?;
      }
    }
    Ok(text)
  } else {
    Ok(text)
  }
}

pub fn process_markdown_text(
  text: &str,
  slur_regex: &Regex,
  url_blocklist: &RegexSet,
) -> LemmyResult<String> {
  let text = normalize_bbcode(text);
  let text = remove_slurs(&text, slur_regex);
  let text = clean_urls_skip_code_links(&text);
  markdown_check_for_blocked_urls(&text, url_blocklist)?;
  Ok(text)
}

pub async fn process_markdown_opt(
  text: &Option<String>,
  slur_regex: &Regex,
  url_blocklist: &RegexSet,
  local_site: &LocalSite,
  context: &Data<LemmyContext>,
) -> LemmyResult<Option<String>> {
  match text {
    Some(t) => process_markdown(t, slur_regex, url_blocklist, local_site, context)
      .await
      .map(Some),
    None => Ok(None),
  }
}

/// A wrapper for `proxy_image_link` for use in tests.
///
/// The parameter `force_image_proxy` is the config value of `pictrs.image_proxy`. Its necessary to
/// pass as separate parameter so it can be changed in tests.
async fn proxy_image_link_internal(
  link: Url,
  local_site: &LocalSite,
  is_thumbnail: bool,
  context: &Data<LemmyContext>,
) -> LemmyResult<DbUrl> {
  context.is_valid_ip(&link).await?;
  // Dont rewrite links pointing to local domain.
  if link.domain() == Some(context.hostname()) {
    Ok(link.into())
  } else if local_site.image_mode == ImageMode::ProxyAllImages {
    RemoteImage::create(&mut context.pool(), vec![link.clone()]).await?;

    let proxied = build_proxied_image_url(&link, is_thumbnail, local_site, context)?;
    // This should fail softly, since pictrs might not even be running
    let details_res = fetch_pictrs_proxied_image_details(&link, context).await;

    if let Ok(details) = details_res {
      let details_form = details.build_image_details_form(&link, Some(link.to_string()));
      ImageDetails::create(&mut context.pool(), &details_form).await?;
    };

    Ok(proxied.into())
  } else {
    Ok(link.into())
  }
}

/// Rewrite a link to go through `/api/v4/image_proxy` endpoint. This is only for remote urls and
/// if image_proxy setting is enabled.
pub async fn proxy_image_link(
  link: Url,
  local_site: &LocalSite,
  is_thumbnail: bool,
  context: &Data<LemmyContext>,
) -> LemmyResult<DbUrl> {
  proxy_image_link_internal(link, local_site, is_thumbnail, context).await
}

pub async fn proxy_image_link_opt_apub(
  link: Option<Url>,
  local_site: &LocalSite,
  context: &Data<LemmyContext>,
) -> LemmyResult<Option<DbUrl>> {
  if let Some(l) = link {
    proxy_image_link(l, local_site, false, context)
      .await
      .map(Some)
  } else {
    Ok(None)
  }
}

fn build_proxied_image_url(
  link: &Url,
  is_thumbnail: bool,
  local_site: &LocalSite,
  context: &LemmyContext,
) -> LemmyResult<Url> {
  let mut url = format!(
    "{}/api/v4/image/proxy?url={}",
    context.protocol_and_hostname(),
    encode(link.as_str()),
  );
  if is_thumbnail {
    url = format!("{url}&max_size={}", local_site.image_max_thumbnail_size);
  }
  Ok(Url::parse(&url)?)
}

pub async fn local_user_view_from_jwt(
  jwt: &str,
  context: &LemmyContext,
  feed_only: bool,
  expected_local_site_id: Option<LocalSiteId>,
) -> LemmyResult<LocalUserView> {
  let local_user_id = Claims::validate(jwt, context, feed_only, expected_local_site_id)
    .await
    .with_lemmy_type(LemmyErrorType::NotLoggedIn)?;
  let local_user_view = LocalUserView::read(&mut context.pool(), local_user_id).await?;
  check_local_user_banned_or_deleted(&local_user_view)?;

  Ok(local_user_view)
}

pub fn read_auth_token(req: &HttpRequest) -> LemmyResult<Option<String>> {
  // Try reading jwt from auth header
  if let Ok(header) = Authorization::<Bearer>::parse(req) {
    Ok(Some(header.as_ref().token().to_string()))
  }
  // If that fails, try to read from cookie
  else if let Some(cookie) = &req.cookie_0_18(AUTH_COOKIE_NAME) {
    Ok(Some(cookie.value().to_string()))
  }
  // Otherwise, there's no auth
  else {
    Ok(None)
  }
}

/// Return the client address using verified forwarding information only.
pub fn client_ip(req: &HttpRequest) -> Option<IpAddr> {
  lemmy_utils::client_ip::trusted_client_ip(req)
}

/// Parse an address that may include a port or a comma-separated forwarded list.
pub fn parse_client_ip(raw: &str) -> Option<IpAddr> {
  let first = raw.split(',').next()?.trim();
  if let Ok(ip) = IpAddr::from_str(first) {
    return Some(ip);
  }
  SocketAddr::from_str(first).ok().map(|socket| socket.ip())
}

/// Returns error if new comment exceeds maximum depth.
///
/// Top-level comments have a path like `0.123` where 123 is the comment id. At the second level
/// it is `0.123.456`, containing the parent id and current comment id.
pub fn check_comment_depth(comment: &Comment) -> LemmyResult<()> {
  let path = &comment.path.0;
  let length = path.split('.').count();
  // Need to increment by one because the path always starts with 0
  if length > MAX_COMMENT_DEPTH_LIMIT + 1 {
    Err(LemmyErrorType::MaxCommentDepthReached.into())
  } else {
    Ok(())
  }
}

pub async fn update_post_tags(
  pool: &mut DbPool<'_>,
  post: &Post,
  community_tag_ids: &[CommunityTagId],
) -> LemmyResult<()> {
  // validate tags
  let community_tags = CommunityTag::read_for_community(pool, post.community_id)
    .await?
    .into_iter()
    .map(|t| t.id)
    .collect::<HashSet<_>>();
  if !community_tags.is_superset(&community_tag_ids.iter().copied().collect()) {
    return Err(LemmyErrorType::TagNotInCommunity.into());
  }
  PostCommunityTag::update(pool, post, community_tag_ids).await?;
  Ok(())
}

/// Returns default listing type, depending if the query is for frontpage or community.
pub fn listing_type_with_default(
  type_: Option<ListingType>,
  local_user: Option<&LocalUser>,
  local_site: &LocalSite,
  community_id: Option<CommunityId>,
) -> ListingType {
  // On frontpage use listing type from param or admin configured default
  if community_id.is_none() {
    type_.unwrap_or(
      local_user
        .map(|u| u.default_listing_type)
        .unwrap_or(local_site.default_post_listing_type),
    )
  } else {
    // inside of community show everything
    ListingType::All
  }
}

/// Returns a default instance-level post sort type, if none is given by the user.
/// Order is type, local user default, then site default.
pub fn post_sort_type_with_default(
  type_: Option<PostSortType>,
  local_user: Option<&LocalUser>,
  local_site: &LocalSite,
) -> PostSortType {
  type_.unwrap_or(
    local_user
      .map(|u| u.default_post_sort_type)
      .unwrap_or(local_site.default_post_sort_type),
  )
}

/// Returns a default post_time_range.
/// Order is the given, then local user default, then site default.
/// If zero is given, then the output is None.
pub fn time_range_seconds_with_default(
  secs: Option<i32>,
  local_user: Option<&LocalUser>,
  local_site: &LocalSite,
) -> Option<i32> {
  let out = secs
    .or(local_user.and_then(|u| u.default_post_time_range_seconds))
    .or(local_site.default_post_time_range_seconds);

  // A zero is an override to None
  if out.is_some_and(|o| o == 0) {
    None
  } else {
    out
  }
}

/// Returns a default instance-level comment sort type, if none is given by the user.
/// Order is type, local user default, then site default.
pub fn comment_sort_type_with_default(
  type_: Option<CommentSortType>,
  local_user: Option<&LocalUser>,
  local_site: &LocalSite,
) -> CommentSortType {
  type_.unwrap_or(
    local_user
      .map(|u| u.default_comment_sort_type)
      .unwrap_or(local_site.default_comment_sort_type),
  )
}

/// Returns a default page fetch limit.
/// Order is the given, then local user default, then site default.
pub fn fetch_limit_with_default(
  limit: Option<i64>,
  local_user: Option<&LocalUser>,
  local_site: &LocalSite,
) -> i64 {
  limit.unwrap_or(
    local_user
      .map(|u| i64::from(u.default_items_per_page))
      .unwrap_or(i64::from(local_site.default_items_per_page)),
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use diesel_ltree::Ltree;
  use lemmy_db_schema::test_data::TestData;
  use lemmy_db_schema_file::newtypes::{CommentId, LanguageId};
  use pretty_assertions::assert_eq;
  use serial_test::serial;

  #[test]
  fn test_parse_client_ip() {
    assert_eq!(
      Some("203.0.113.7".parse().unwrap()),
      parse_client_ip("203.0.113.7")
    );
    assert_eq!(
      Some("203.0.113.7".parse().unwrap()),
      parse_client_ip("203.0.113.7:443")
    );
    assert_eq!(
      Some("2001:db8::1".parse().unwrap()),
      parse_client_ip("2001:db8::1")
    );
    assert_eq!(
      Some("2001:db8::1".parse().unwrap()),
      parse_client_ip("[2001:db8::1]:443")
    );
    assert_eq!(
      Some("203.0.113.7".parse().unwrap()),
      parse_client_ip("203.0.113.7, 10.0.0.1")
    );
    assert_eq!(None, parse_client_ip("not-an-ip"));
  }

  #[tokio::test]
  #[serial]
  async fn global_community_actions_require_site_ownership_or_mod_role() -> LemmyResult<()> {
    use lemmy_db_schema::source::{
      community::{CommunityInsertForm, CommunityModeratorForm},
      instance::Instance,
      local_site::{LocalSite, LocalSiteInsertForm},
      local_user::{LocalUser, LocalUserInsertForm},
      person::PersonInsertForm,
      site::SiteUpsertForm,
    };

    let context = LemmyContext::init_test_context().await;
    let pool = &mut context.pool();
    let data = TestData::create(pool).await?;
    LocalUser::create(
      pool,
      &LocalUserInsertForm {
        local_site_id: data.local_site.id,
        ..LocalUserInsertForm::test_form_admin(data.person.id)
      },
      vec![],
    )
    .await?;
    let admin = LocalUserView::read_person(pool, data.person.id).await?;
    let own = Community::create(
      pool,
      &CommunityInsertForm {
        origin_local_site_id: Some(data.local_site.id),
        ..CommunityInsertForm::new(data.instance.id, "owned".into(), "key".into())
      },
    )
    .await?;
    let remote = Community::create(
      pool,
      &CommunityInsertForm {
        local: Some(false),
        ..CommunityInsertForm::new(data.instance.id, "remote".into(), "key".into())
      },
    )
    .await?;
    let other_instance = Instance::read_or_create(pool, "other-auth.example").await?;
    let other_site = Site::create(
      pool,
      &SiteUpsertForm::new("other".into(), other_instance.id),
    )
    .await?;
    let other_system = Person::create(
      pool,
      &PersonInsertForm::test_form(other_instance.id, "system"),
    )
    .await?;
    let other_local_site = LocalSite::create(
      pool,
      &LocalSiteInsertForm::new(other_site.id, other_system.id, "other-auth.example".into()),
    )
    .await?;
    let other_community = Community::create(
      pool,
      &CommunityInsertForm {
        origin_local_site_id: Some(other_local_site.id),
        ..CommunityInsertForm::new(other_instance.id, "other".into(), "key".into())
      },
    )
    .await?;
    assert!(
      check_community_global_mod_action(&admin, &own, false, pool)
        .await
        .is_ok()
    );
    assert!(
      check_community_global_mod_action(&admin, &remote, false, pool)
        .await
        .is_err()
    );
    assert!(
      check_community_global_mod_action(&admin, &other_community, false, pool)
        .await
        .is_err()
    );
    CommunityActions::join(
      pool,
      &CommunityModeratorForm::new(remote.id, admin.person.id),
    )
    .await?;
    assert!(
      check_community_global_mod_action(&admin, &remote, false, pool)
        .await
        .is_ok()
    );
    Instance::delete(pool, other_instance.id).await?;
    data.delete(pool).await
  }

  #[tokio::test]
  #[serial]
  async fn site_local_community_helpers_require_admin_and_visibility() -> LemmyResult<()> {
    use lemmy_db_schema::{
      impls::presence::ensure_community_site,
      source::{
        community::CommunityInsertForm,
        community_ban::{CommunityBan, CommunityBanForm},
        instance::Instance,
        local_site::{LocalSite, LocalSiteInsertForm},
        local_user::{LocalUser, LocalUserInsertForm},
        person::PersonInsertForm,
        site::SiteUpsertForm,
      },
    };

    let context = LemmyContext::init_test_context().await;
    let pool = &mut context.pool();
    let data = TestData::create(pool).await?;
    LocalUser::create(
      pool,
      &LocalUserInsertForm {
        local_site_id: data.local_site.id,
        ..LocalUserInsertForm::test_form_admin(data.person.id)
      },
      vec![],
    )
    .await?;
    let admin = LocalUserView::read_person(pool, data.person.id).await?;

    let member_person = Person::create(
      pool,
      &PersonInsertForm::test_form(data.instance.id, "site_local_member"),
    )
    .await?;
    LocalUser::create(
      pool,
      &LocalUserInsertForm {
        local_site_id: data.local_site.id,
        ..LocalUserInsertForm::test_form(member_person.id)
      },
      vec![],
    )
    .await?;
    let member = LocalUserView::read_person(pool, member_person.id).await?;

    let remote = Community::create(
      pool,
      &CommunityInsertForm {
        local: Some(false),
        ..CommunityInsertForm::new(data.instance.id, "site_local_remote".into(), "key".into())
      },
    )
    .await?;

    assert!(
      check_site_local_community_admin_action(&admin, &remote, pool)
        .await
        .is_err()
    );
    ensure_community_site(pool, data.local_site.id, remote.id).await?;
    assert!(
      check_site_local_community_admin_action(&admin, &remote, pool)
        .await
        .is_ok()
    );
    assert!(
      check_site_local_community_admin_action(&member, &remote, pool)
        .await
        .is_err()
    );

    let other_instance = Instance::read_or_create(pool, "site-local-other.example").await?;
    let other_site = Site::create(
      pool,
      &SiteUpsertForm::new("other".into(), other_instance.id),
    )
    .await?;
    let other_system = Person::create(
      pool,
      &PersonInsertForm::test_form(other_instance.id, "site_local_other_system"),
    )
    .await?;
    let other_local_site = LocalSite::create(
      pool,
      &LocalSiteInsertForm::new(
        other_site.id,
        other_system.id,
        other_instance.domain.clone(),
      ),
    )
    .await?;

    CommunityBan::ban(pool, &CommunityBanForm::new(data.local_site.id, remote.id)).await?;
    assert!(
      check_community_not_banned(pool, data.local_site.id, remote.id)
        .await
        .is_err()
    );
    assert!(
      check_community_not_banned(pool, other_local_site.id, remote.id)
        .await
        .is_ok()
    );

    Instance::delete(pool, other_instance.id).await?;
    data.delete(pool).await
  }

  #[test]
  #[rustfmt::skip]
  fn password_length() {
    assert!(password_length_check("Õ¼¾°3yË,o¸ãtÌÈú|ÇÁÙAøüÒI©·¤(T]/ð>æºWæ[C¤bªWöaÃÎñ·{=û³&§½K/c").is_ok());
    assert!(password_length_check("1234567890").is_ok());
    assert!(password_length_check("short").is_err());
    assert!(password_length_check("looooooooooooooooooooooooooooooooooooooooooooooooooooooooooong").is_err());
  }

  #[test]
  fn honeypot() {
    assert!(honeypot_check(&None).is_ok());
    assert!(honeypot_check(&Some(String::new())).is_ok());
    assert!(honeypot_check(&Some("1".to_string())).is_err());
    assert!(honeypot_check(&Some("message".to_string())).is_err());
  }

  #[test]
  fn test_limit_ban_term() -> LemmyResult<()> {
    // Ban expires in past, should throw error
    assert!(limit_expire_time(Utc::now() - Days::new(5)).is_err());

    // Legitimate ban term, return same value
    let fourteen_days = Utc::now() + Days::new(14);
    assert_eq!(limit_expire_time(fourteen_days)?, Some(fourteen_days));
    let nine_years = Utc::now() + Days::new(365 * 9);
    assert_eq!(limit_expire_time(nine_years)?, Some(nine_years));

    // Too long ban term, changes to None (permanent ban)
    assert_eq!(limit_expire_time(Utc::now() + Days::new(365 * 11))?, None);

    Ok(())
  }

  #[tokio::test]
  #[serial]
  async fn test_proxy_image_link() -> LemmyResult<()> {
    let context = LemmyContext::init_test_context().await;

    let pool = &mut context.pool();
    let test_data = TestData::create(pool).await?;
    let local_site = &test_data.local_site;

    // image from local domain is unchanged
    let local_url = Url::parse("http://lemmy-alpha/image.png")?;
    let proxied = proxy_image_link_internal(local_url.clone(), local_site, false, &context).await?;
    assert_eq!(&local_url, proxied.inner());

    // image from remote domain is proxied
    let remote_image = Url::parse("http://lemmy-beta/image.png")?;
    let proxied =
      proxy_image_link_internal(remote_image.clone(), local_site, false, &context).await?;
    assert_eq!(
      "https://lemmy-alpha/api/v4/image/proxy?url=http%3A%2F%2Flemmy-beta%2Fimage.png",
      proxied.as_str()
    );

    // This fails, because the details can't be fetched without pictrs running,
    // And a remote image won't be inserted.
    assert!(
      RemoteImage::validate(&mut context.pool(), remote_image.into())
        .await
        .is_ok()
    );

    test_data.delete(&mut context.pool()).await?;
    Ok(())
  }

  #[test]
  fn test_process_markdown_normalizes_bbcode() -> LemmyResult<()> {
    let slur_regex = Regex::new("never-match-a-slur")?;
    let url_blocklist = RegexSet::new(Vec::<String>::new())?;
    let source = "[url=https://example.org]Example[/url]\n\n[img]/pictrs/image/example.png[/img]\n\n[spoiler]hidden[/spoiler]";

    let processed = process_markdown_text(source, &slur_regex, &url_blocklist)?;

    assert!(processed.contains("[Example](<https://example.org/>)"));
    assert!(processed.contains("![](</pictrs/image/example.png>)"));
    assert!(processed.contains("[spoiler]hidden[/spoiler]"));

    let blocked_hosts = RegexSet::new([r"blocked\.example"])?;
    assert!(
      process_markdown_text(
        "[url=https://blocked.example]x[/url]",
        &slur_regex,
        &blocked_hosts
      )
      .is_err()
    );

    Ok(())
  }

  #[test]
  fn test_comment_depth() -> LemmyResult<()> {
    let mut comment = Comment {
      id: CommentId(0),
      creator_id: PersonId(0),
      post_id: PostId(0),
      community_id: CommunityId(0),
      content: String::new(),
      removed: false,
      published_at: Utc::now(),
      updated_at: None,
      deleted: false,
      ap_id: Url::parse("http://example.com")?.into(),
      local: false,
      path: Ltree("0.123".to_string()),
      distinguished: false,
      language_id: LanguageId(0),
      score: 0,
      upvotes: 0,
      downvotes: 0,
      child_count: 0,
      hot_rank: 0.0,
      controversy_rank: 0.0,
      report_count: 0,
      unresolved_report_count: 0,
      federation_pending: false,
      locked: false,
      origin_local_site_id: None,
    };
    assert!(check_comment_depth(&comment).is_ok());
    comment.path = Ltree("0.123.456".to_string());
    assert!(check_comment_depth(&comment).is_ok());

    // build path with items 1 to 50 which is still acceptable
    let mut path = "0.1.2.3.4.5.6.7.8.9.10.11.12.13.14.15.16.17.18.19.20.21.22.23.24.25.26.27.28.29.30.31.32.33.34.35.36.37.38.39.40.41.42.43.44.45.46.47.48.49.50".to_string();
    comment.path = Ltree(path.clone());
    assert!(check_comment_depth(&comment).is_ok());

    // add one more item and we exceed the max depth
    path.push_str(".51");
    comment.path = Ltree(path);
    assert!(check_comment_depth(&comment).is_err());
    Ok(())
  }

  #[test]
  fn test_build_totp() {
    let generated_secret = generate_totp_2fa_secret();
    let totp = build_totp_2fa("lemmy.ml", "my_name", &generated_secret);
    assert!(totp.is_ok());
  }

  #[test]
  fn test_auth_cookie_attributes() {
    let cookie = auth_cookie("token", true, false);
    assert_eq!(cookie.name(), AUTH_COOKIE_NAME);
    assert_eq!(cookie.value(), "token");
    assert_eq!(cookie.path(), Some("/"));
    assert_eq!(cookie.http_only(), Some(true));
    assert_eq!(cookie.secure(), Some(true));
    assert_eq!(cookie.same_site(), Some(SameSite::Lax));
    assert_eq!(cookie.max_age(), Some(CookieDuration::days(7)));

    let removal = remove_auth_cookie(true);
    assert_eq!(removal.name(), AUTH_COOKIE_NAME);
    assert_eq!(removal.max_age(), Some(CookieDuration::ZERO));
  }
}
