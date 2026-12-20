use activitypub_federation::config::Data;
use actix_web::web::Json;
use lemmy_api_utils::{
  build_response::build_post_response,
  context::LemmyContext,
  send_activity::{ActivityChannel, SendActivityData},
  utils::{check_community_global_mod_action, is_admin},
};
use lemmy_db_schema::{
  PostFeatureType,
  impls::presence::set_post_site_featured,
  source::{
    modlog::{Modlog, ModlogInsertForm},
    post::{Post, PostUpdateForm},
  },
};
use lemmy_db_views_local_user::LocalUserView;
use lemmy_db_views_post::{
  PostView,
  api::{FeaturePost, PostResponse},
};
use lemmy_diesel_utils::traits::Crud;
use lemmy_utils::error::LemmyResult;

pub async fn feature_post(
  Json(data): Json<FeaturePost>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
) -> LemmyResult<Json<PostResponse>> {
  let post_id = data.post_id;
  let post_view = PostView::read(
    &mut context.pool(),
    post_id,
    Some(&local_user_view.local_user),
    local_user_view.person.instance_id,
    false,
  )
  .await?;
  let orig_post = post_view.post;
  let community = post_view.community;
  if data.feature_type == PostFeatureType::Community {
    check_community_global_mod_action(&local_user_view, &community, false, &mut context.pool())
      .await?;
  } else {
    is_admin(&local_user_view)?;
  }

  // Update the post. Local features are site-scoped and are not federated.
  let post_id = data.post_id;
  let active_site_id = local_user_view.local_user.local_site_id;
  let (post, modlog_form, send_activity) = if data.feature_type == PostFeatureType::Community {
    let post = Post::update(
      &mut context.pool(),
      post_id,
      &PostUpdateForm {
        featured_community: Some(data.featured),
        ..Default::default()
      },
    )
    .await?;
    (
      post,
      ModlogInsertForm::mod_feature_post_community(
        local_user_view.person.id,
        &orig_post,
        data.featured,
      ),
      true,
    )
  } else {
    set_post_site_featured(&mut context.pool(), active_site_id, post_id, data.featured).await?;
    (
      orig_post.clone(),
      ModlogInsertForm::admin_feature_post_site(&local_user_view.person, &orig_post, data.featured),
      false,
    )
  };

  // Mod tables
  Modlog::create(&mut context.pool(), &[modlog_form]).await?;

  if send_activity {
    ActivityChannel::submit_activity(
      SendActivityData::FeaturePost(post, local_user_view.person.clone(), data.featured),
      &context,
    )?;
  }

  build_post_response(&context, orig_post.community_id, local_user_view, post_id).await
}
