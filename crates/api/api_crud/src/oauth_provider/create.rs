use activitypub_federation::config::Data;
use actix_web::web::Json;
use lemmy_api_utils::{
  context::LemmyContext,
  request::validate_public_url_syntax,
  utils::is_admin,
};
use lemmy_db_schema::source::oauth_provider::{AdminOAuthProvider, OAuthProviderInsertForm};
use lemmy_db_views_local_user::LocalUserView;
use lemmy_db_views_site::api::CreateOAuthProvider;
use lemmy_diesel_utils::traits::Crud;
use lemmy_utils::error::LemmyError;
use url::Url;

pub async fn create_oauth_provider(
  Json(data): Json<CreateOAuthProvider>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
) -> Result<Json<AdminOAuthProvider>, LemmyError> {
  // Make sure user is an admin
  is_admin(&local_user_view)?;

  let cloned_data = data.clone();
  let issuer = Url::parse(&cloned_data.issuer)?;
  let authorization_endpoint = Url::parse(&cloned_data.authorization_endpoint)?;
  let token_endpoint = Url::parse(&cloned_data.token_endpoint)?;
  let userinfo_endpoint = Url::parse(&cloned_data.userinfo_endpoint)?;
  validate_public_url_syntax(&issuer)?;
  validate_public_url_syntax(&authorization_endpoint)?;
  validate_public_url_syntax(&token_endpoint)?;
  validate_public_url_syntax(&userinfo_endpoint)?;
  let oauth_provider_form = OAuthProviderInsertForm {
    local_site_id: local_user_view.local_user.local_site_id,
    display_name: cloned_data.display_name,
    issuer: issuer.into(),
    authorization_endpoint: authorization_endpoint.into(),
    token_endpoint: token_endpoint.into(),
    userinfo_endpoint: userinfo_endpoint.into(),
    id_claim: cloned_data.id_claim,
    client_id: data.client_id.clone(),
    client_secret: data.client_secret.clone(),
    scopes: data.scopes.clone(),
    auto_verify_email: data.auto_verify_email,
    account_linking_enabled: data.account_linking_enabled,
    use_pkce: data.use_pkce,
    enabled: data.enabled,
    username_claim: data
      .username_claim
      .clone()
      .filter(|claim| !claim.is_empty()),
  };
  let oauth_provider =
    AdminOAuthProvider::create(&mut context.pool(), &oauth_provider_form).await?;
  crate::site::read::invalidate_site_response(local_user_view.local_user.local_site_id).await;
  Ok(Json(oauth_provider))
}
