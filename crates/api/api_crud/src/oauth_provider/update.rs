use activitypub_federation::config::Data;
use actix_web::web::Json;
use chrono::Utc;
use lemmy_api_utils::{
  context::LemmyContext,
  request::validate_public_url_syntax,
  utils::is_admin,
};
use lemmy_db_schema::source::oauth_provider::{AdminOAuthProvider, OAuthProviderUpdateForm};
use lemmy_db_views_local_user::LocalUserView;
use lemmy_db_views_site::api::EditOAuthProvider;
use lemmy_diesel_utils::utils::{
  diesel_required_string_update, diesel_required_url_update, diesel_string_update,
};
use lemmy_utils::error::LemmyError;
use url::Url;

pub async fn edit_oauth_provider(
  Json(data): Json<EditOAuthProvider>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
) -> Result<Json<AdminOAuthProvider>, LemmyError> {
  // Make sure user is an admin
  is_admin(&local_user_view)?;

  let cloned_data = data.clone();
  for endpoint in [
    cloned_data.authorization_endpoint.as_deref(),
    cloned_data.token_endpoint.as_deref(),
    cloned_data.userinfo_endpoint.as_deref(),
  ]
  .into_iter()
  .flatten()
  .filter(|endpoint| !endpoint.is_empty())
  {
    validate_public_url_syntax(&Url::parse(endpoint)?)?;
  }
  let oauth_provider_form = OAuthProviderUpdateForm {
    display_name: diesel_required_string_update(cloned_data.display_name.as_deref()),
    authorization_endpoint: diesel_required_url_update(
      cloned_data.authorization_endpoint.as_deref(),
    )?,
    token_endpoint: diesel_required_url_update(cloned_data.token_endpoint.as_deref())?,
    userinfo_endpoint: diesel_required_url_update(cloned_data.userinfo_endpoint.as_deref())?,
    id_claim: diesel_required_string_update(data.id_claim.as_deref()),
    client_secret: diesel_required_string_update(data.client_secret.as_deref()),
    scopes: diesel_required_string_update(data.scopes.as_deref()),
    auto_verify_email: data.auto_verify_email,
    account_linking_enabled: data.account_linking_enabled,
    enabled: data.enabled,
    use_pkce: data.use_pkce,
    updated_at: Some(Some(Utc::now())),
    username_claim: diesel_string_update(data.username_claim.as_deref()),
  };

  let update_result = AdminOAuthProvider::update_for_site(
    &mut context.pool(),
    data.id,
    local_user_view.local_user.local_site_id,
    &oauth_provider_form,
  )
  .await?;
  let oauth_provider = update_result;
  crate::site::read::invalidate_site_response(local_user_view.local_user.local_site_id).await;
  Ok(Json(oauth_provider))
}
