use activitypub_federation::config::Data;
use actix_web::web::Json;
use chrono::Utc;
use lemmy_api_utils::{
  build_response::build_community_response,
  context::LemmyContext,
  send_activity::{ActivityChannel, SendActivityData},
  tenant::TenantContext,
  utils::{
    check_community_global_mod_action, check_nsfw_allowed, get_url_blocklist, process_markdown_opt,
    slur_regex,
  },
};
use lemmy_db_schema::source::{
  actor_language::{CommunityLanguage, SiteLanguage},
  community::{Community, CommunityUpdateForm},
  modlog::{Modlog, ModlogInsertForm},
};
use lemmy_db_schema_file::enums::CommunityVisibility;
use lemmy_db_views_community::api::{CommunityResponse, EditCommunity};
use lemmy_db_views_local_user::LocalUserView;
use lemmy_diesel_utils::{traits::Crud, utils::diesel_string_update};
use lemmy_utils::{
  error::{LemmyErrorType, LemmyResult},
  utils::{
    slurs::{check_slurs, check_slurs_opt},
    validation::{is_valid_body_field, is_valid_display_name, is_valid_local_actor_name},
  },
};

pub async fn edit_community(
  Json(data): Json<EditCommunity>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
  tenant: TenantContext,
) -> LemmyResult<Json<CommunityResponse>> {
  let local_site = tenant.local_site().clone();

  let slur_regex = slur_regex(&context).await?;
  let url_blocklist = get_url_blocklist(&context).await?;
  check_slurs_opt(&data.title, &slur_regex)?;
  check_slurs_opt(&data.summary, &slur_regex)?;
  check_nsfw_allowed(data.nsfw, Some(&local_site))?;

  let title = data.title.as_ref().map(|x| x.trim().to_string());
  let title = diesel_string_update(title.as_deref());
  if let Some(Some(title)) = &title {
    check_slurs(title, &slur_regex)?;
    is_valid_display_name(title)?;
  }

  let sidebar = diesel_string_update(
    process_markdown_opt(
      &data.sidebar,
      &slur_regex,
      &url_blocklist,
      &local_site,
      &context,
    )
    .await?
    .as_deref(),
  );
  if let Some(Some(sidebar)) = &sidebar {
    is_valid_body_field(sidebar, false)?;
  }

  let summary = diesel_string_update(data.summary.as_deref());
  if let Some(name) = &data.name {
    is_valid_local_actor_name(name, local_site.federation_enabled)?;
    check_slurs(name, &slur_regex)?;
  }

  let old_community = Community::read(&mut context.pool(), data.community_id).await?;

  // Verify its a mod (only mods can edit it)
  check_community_global_mod_action(&local_user_view, &old_community, false, &mut context.pool())
    .await?;

  if old_community.origin_local_site_id != Some(local_site.id) {
    return Err(LemmyErrorType::NotFound.into());
  }
  if data.policy.is_some() && data.visibility.is_some()
    || data.policy.as_ref().is_some_and(|policy| !policy.valid())
    || data.visibility.is_some() && old_community.policy().and_then(|p| p.as_legacy()).is_none()
  {
    return Err(LemmyErrorType::InvalidCommunityPolicy.into());
  }
  if let Some(name) = &data.name
    && name != &old_community.name
  {
    Community::check_name_available(&mut context.pool(), local_site.id, name, old_community.id)
      .await?;
  }

  let community_id = data.community_id;
  if let Some(languages) = data.discussion_languages.clone() {
    let site_languages = SiteLanguage::read_local_raw(&mut context.pool()).await?;
    // check that community languages are a subset of site languages
    // https://stackoverflow.com/a/64227550
    let is_subset = languages.iter().all(|item| site_languages.contains(item));
    if !is_subset {
      return Err(LemmyErrorType::LanguageNotAllowed.into());
    }
    CommunityLanguage::update(&mut context.pool(), languages, community_id).await?;
  }

  let community_form = CommunityUpdateForm {
    name: data.name.clone(),
    title,
    sidebar,
    summary,
    nsfw: data.nsfw,
    posting_restricted_to_mods: data.posting_restricted_to_mods,
    visibility: data
      .policy
      .as_ref()
      .map(|p| p.as_legacy().unwrap_or(CommunityVisibility::Private))
      .or(data.visibility),
    access_policy: data
      .policy
      .as_ref()
      .map(|p| p.access_policy.as_str().to_owned()),
    require_login: data.policy.as_ref().map(|p| p.require_login),
    federated: data.policy.as_ref().map(|p| p.federated),
    directory_visible: data.policy.as_ref().map(|p| p.directory_visible),
    hide_from_aggregate_feeds: data.policy.as_ref().map(|p| p.hide_from_aggregate_feeds),
    join_policy: data
      .policy
      .as_ref()
      .map(|p| p.join_policy.as_str().to_owned()),
    post_upvotes: data.post_upvotes,
    post_downvotes: data.post_downvotes,
    comment_upvotes: data.comment_upvotes,
    comment_downvotes: data.comment_downvotes,
    updated_at: Some(Some(Utc::now())),
    ..Default::default()
  };

  let community_id = data.community_id;
  let community = Community::update(&mut context.pool(), community_id, &community_form).await?;

  let visibility_changed = old_community.visibility != community.visibility;
  if visibility_changed {
    let form = ModlogInsertForm::mod_change_community_visibility(
      local_user_view.person.id,
      data.community_id,
    );
    Modlog::create(&mut context.pool(), &[form]).await?;
  }

  // If community visibility was changed to a non-federated mode, mark it as deleted on other
  // instances. Also restore it if visibility is changed to a federated mode again.
  if old_community.can_federate() != community.can_federate() {
    let mark_deleted = !community.can_federate();
    let activity = SendActivityData::CommunityFederationTransition(
      local_user_view.person.clone(),
      community.clone(),
      mark_deleted,
    );
    ActivityChannel::submit_activity(activity, &context)?;
  }

  ActivityChannel::submit_activity(
    SendActivityData::UpdateCommunity(local_user_view.person.clone(), community),
    &context,
  )?;

  build_community_response(&context, local_user_view, community_id).await
}
