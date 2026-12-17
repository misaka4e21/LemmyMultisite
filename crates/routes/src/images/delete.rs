use super::utils::delete_old_image;
use actix_web::web::*;
use lemmy_api_utils::{
  context::LemmyContext,
  request::delete_queued_image_alias,
  tenant::TenantContext,
  utils::{check_community_shared_action, is_admin},
};
use lemmy_db_schema::source::{
  community::{Community, CommunityUpdateForm},
  media::MediaReference,
  person::{Person, PersonUpdateForm},
  site::{Site, SiteUpdateForm},
};
use lemmy_db_views_community::api::CommunityIdQuery;
use lemmy_db_views_local_image::api::DeleteImageParams;
use lemmy_db_views_local_user::LocalUserView;
use lemmy_db_views_site::api::SuccessResponse;
use lemmy_diesel_utils::traits::Crud;
use lemmy_utils::error::{LemmyErrorType, LemmyResult};

pub async fn delete_site_icon(
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
  tenant: TenantContext,
) -> LemmyResult<Json<SuccessResponse>> {
  let site = tenant.site().clone();
  is_admin(&local_user_view)?;

  delete_old_image(
    &site.icon,
    None,
    tenant.local_site().id,
    local_user_view.person.id,
    &context,
  )
  .await?;

  let form = SiteUpdateForm {
    icon: Some(None),
    ..Default::default()
  };
  Site::update(&mut context.pool(), site.id, &form).await?;

  Ok(Json(SuccessResponse::default()))
}
pub async fn delete_site_banner(
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
  tenant: TenantContext,
) -> LemmyResult<Json<SuccessResponse>> {
  let site = tenant.site().clone();
  is_admin(&local_user_view)?;

  delete_old_image(
    &site.banner,
    None,
    tenant.local_site().id,
    local_user_view.person.id,
    &context,
  )
  .await?;

  let form = SiteUpdateForm {
    banner: Some(None),
    ..Default::default()
  };
  Site::update(&mut context.pool(), site.id, &form).await?;

  Ok(Json(SuccessResponse::default()))
}

pub async fn delete_community_icon(
  Json(data): Json<CommunityIdQuery>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
) -> LemmyResult<Json<SuccessResponse>> {
  let community = Community::read(&mut context.pool(), data.id).await?;
  check_community_shared_action(&local_user_view, &community, false, &mut context.pool()).await?;

  delete_old_image(
    &community.icon,
    None,
    local_user_view.local_user.local_site_id,
    local_user_view.person.id,
    &context,
  )
  .await?;

  let form = CommunityUpdateForm {
    icon: Some(None),
    ..Default::default()
  };
  Community::update(&mut context.pool(), community.id, &form).await?;

  Ok(Json(SuccessResponse::default()))
}

pub async fn delete_community_banner(
  Json(data): Json<CommunityIdQuery>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
) -> LemmyResult<Json<SuccessResponse>> {
  let community = Community::read(&mut context.pool(), data.id).await?;
  check_community_shared_action(&local_user_view, &community, false, &mut context.pool()).await?;

  delete_old_image(
    &community.banner,
    None,
    local_user_view.local_user.local_site_id,
    local_user_view.person.id,
    &context,
  )
  .await?;

  let form = CommunityUpdateForm {
    banner: Some(None),
    ..Default::default()
  };
  Community::update(&mut context.pool(), community.id, &form).await?;

  Ok(Json(SuccessResponse::default()))
}

pub async fn delete_user_avatar(
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
) -> LemmyResult<Json<SuccessResponse>> {
  delete_old_image(
    &local_user_view.person.avatar,
    None,
    local_user_view.local_user.local_site_id,
    local_user_view.person.id,
    &context,
  )
  .await?;

  let form = PersonUpdateForm {
    avatar: Some(None),
    ..Default::default()
  };
  Person::update(&mut context.pool(), local_user_view.person.id, &form).await?;

  Ok(Json(SuccessResponse::default()))
}

pub async fn delete_user_banner(
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
) -> LemmyResult<Json<SuccessResponse>> {
  delete_old_image(
    &local_user_view.person.banner,
    None,
    local_user_view.local_user.local_site_id,
    local_user_view.person.id,
    &context,
  )
  .await?;

  let form = PersonUpdateForm {
    banner: Some(None),
    ..Default::default()
  };
  Person::update(&mut context.pool(), local_user_view.person.id, &form).await?;

  Ok(Json(SuccessResponse::default()))
}

/// Deletes an image for a specific user.
pub async fn delete_image(
  Json(data): Json<DeleteImageParams>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
) -> LemmyResult<Json<SuccessResponse>> {
  let local_site_id = local_user_view.local_user.local_site_id;
  let person_id = local_user_view.person.id;
  MediaReference::validate_by_alias_and_user(
    &mut context.pool(),
    &data.filename,
    local_site_id,
    person_id,
  )
  .await?;

  let delete_alias = MediaReference::delete_for_site_and_user(
    &mut context.pool(),
    &data.filename,
    local_site_id,
    person_id,
  )
  .await?;
  if delete_alias {
    delete_queued_image_alias(&data.filename, &context).await?;
  }

  Ok(Json(SuccessResponse::default()))
}

/// Deletes an image reference from the current site, only for admins.
pub async fn delete_image_admin(
  Json(data): Json<DeleteImageParams>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
) -> LemmyResult<Json<SuccessResponse>> {
  is_admin(&local_user_view)?;
  let site_id = local_user_view.local_user.local_site_id;
  if context.site_view()?.local_site.id != site_id {
    return Err(LemmyErrorType::NotFound.into());
  }
  if MediaReference::delete_for_site(&mut context.pool(), &data.filename, site_id, None).await? {
    delete_queued_image_alias(&data.filename, &context).await?;
  }

  Ok(Json(SuccessResponse::default()))
}
