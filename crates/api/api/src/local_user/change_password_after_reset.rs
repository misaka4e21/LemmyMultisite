use actix_web::web::{Data, Json};
use lemmy_api_utils::{context::LemmyContext, tenant::TenantContext, utils::password_length_check};
use lemmy_db_schema::source::{
  local_user::LocalUser, login_token::LoginToken, password_reset_request::PasswordResetRequest,
};
use lemmy_db_views_site::api::{ChangePasswordAfterReset, SuccessResponse};
use lemmy_utils::error::{LemmyErrorType, LemmyResult};

pub async fn change_password_after_reset(
  Json(data): Json<ChangePasswordAfterReset>,
  context: Data<LemmyContext>,
  tenant: TenantContext,
) -> LemmyResult<Json<SuccessResponse>> {
  // Fetch the user_id from the token
  let token = data.token.clone();
  let local_user_id = PasswordResetRequest::read_and_delete_for_site(
    &mut context.pool(),
    &token,
    tenant.local_site().id,
  )
  .await?
  .local_user_id;

  password_length_check(&data.password)?;

  // Make sure passwords match
  if data.password != data.password_verify {
    return Err(LemmyErrorType::PasswordsDoNotMatch.into());
  }

  // Update the user with the new password
  let password = data.password.clone();
  LocalUser::update_password(&mut context.pool(), local_user_id, &password).await?;

  LoginToken::invalidate_all(&mut context.pool(), local_user_id).await?;

  Ok(Json(SuccessResponse::default()))
}
