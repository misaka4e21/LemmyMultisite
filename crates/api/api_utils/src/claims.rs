use crate::{context::LemmyContext, utils::client_ip};
use actix_web::{HttpRequest, http::header::USER_AGENT};
use chrono::{DateTime, Duration, Utc};
use ipnet::IpNet;
use jsonwebtoken::{DecodingKey, EncodingKey, Header, Validation, decode, encode};
use lemmy_db_schema::source::{
  login_token::{LoginToken, LoginTokenCreateForm},
  user_ip_history::UserIpHistory,
};
use lemmy_db_schema_file::newtypes::{LocalSiteId, LocalUserId};
use lemmy_db_views_local_user::LocalUserView;
use lemmy_diesel_utils::{sensitive::SensitiveString, traits::Crud};
use lemmy_utils::error::{LemmyErrorExt, LemmyErrorType, LemmyResult};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq, Hash)]
pub struct Claims {
  /// local_user_id, standard claim by RFC 7519.
  pub sub: String,
  /// Server domain
  pub iss: String,
  /// Time when this token was issued as UNIX-timestamp in seconds
  pub iat: i64,
  /// Expiration timestamp
  pub exp: i64,
  /// Unique token identifier so logins within the same second do not collide.
  #[serde(default)]
  pub jti: String,
  /// The site that issued this token.
  pub local_site_id: LocalSiteId,
}

impl Claims {
  /// Validate a jwt. `feed_only` must be true to validate feed-only tokens, and false to
  /// validate normal login tokens, so tokens cannot be used across the two purposes.
  pub async fn validate(
    jwt: &str,
    context: &LemmyContext,
    feed_only: bool,
    expected_local_site_id: Option<LocalSiteId>,
  ) -> LemmyResult<LocalUserId> {
    let validation = Validation::default();
    let jwt_secret = &context.secret().jwt_secret;
    let key = DecodingKey::from_secret(jwt_secret.as_ref())
      .with_lemmy_type(LemmyErrorType::NotLoggedIn)?;
    let claims =
      decode::<Claims>(jwt, &key, &validation).with_lemmy_type(LemmyErrorType::NotLoggedIn)?;
    if expected_local_site_id.is_some_and(|site| site != claims.claims.local_site_id) {
      return Err(LemmyErrorType::SiteMismatch.into());
    }
    let user_id = LocalUserId(claims.claims.sub.parse()?);
    LoginToken::validate(&mut context.pool(), user_id, jwt, feed_only).await?;
    Ok(user_id)
  }

  fn generate_token(
    user_id: LocalUserId,
    local_site_id: LocalSiteId,
    context: &LemmyContext,
    exp: DateTime<Utc>,
  ) -> LemmyResult<SensitiveString> {
    let my_claims = Claims {
      sub: user_id.0.to_string(),
      iss: context.hostname().to_string(),
      iat: Utc::now().timestamp(),
      exp: exp.timestamp(),
      jti: uuid::Uuid::new_v4().to_string(),
      local_site_id,
    };
    let secret = &context.secret().jwt_secret;
    let key = EncodingKey::from_secret(secret.as_ref())?;
    Ok(encode(&Header::default(), &my_claims, &key)?.into())
  }

  pub async fn generate(
    user_id: LocalUserId,
    stay_logged_in: Option<bool>,
    req: HttpRequest,
    context: &LemmyContext,
  ) -> LemmyResult<SensitiveString> {
    let now = Utc::now();
    let exp = if stay_logged_in.unwrap_or_default() {
      // Login doesnt expire
      DateTime::<Utc>::MAX_UTC
    } else {
      // Login expires after one week
      now + Duration::weeks(1)
    };
    let local_user = LocalUserView::read(&mut context.pool(), user_id).await?;
    let token = Claims::generate_token(user_id, local_user.local_user.local_site_id, context, exp)?;
    let parsed_ip = client_ip(&req);
    let ip = parsed_ip.map(|ip| ip.to_string());
    let ip_address = parsed_ip.map(IpNet::from);
    let user_agent = req
      .headers()
      .get(USER_AGENT)
      .and_then(|ua| ua.to_str().ok())
      .map(ToString::to_string);
    let form = LoginTokenCreateForm {
      token: token.clone(),
      user_id,
      ip,
      ip_address,
      user_agent,
      feed_only: false,
    };
    LoginToken::create(&mut context.pool(), &form).await?;
    if let (Some(ip_address), Ok(site_view)) = (ip_address, context.site_view()) {
      let limit = site_view.local_site.ip_history_limit;
      if let Err(error) =
        UserIpHistory::record(&mut context.pool(), user_id, ip_address, limit).await
      {
        tracing::warn!("failed to record login IP history: {error}");
      }
    }
    Ok(token)
  }

  pub async fn get_or_generate_feed_only(
    user_id: LocalUserId,
    context: &LemmyContext,
  ) -> LemmyResult<SensitiveString> {
    let pool = &mut context.pool();
    if let Some(token) = LoginToken::read_feed_only(pool, user_id).await? {
      return Ok(token.token);
    }
    let local_user = LocalUserView::read(pool, user_id).await?;
    let token = Claims::generate_token(
      user_id,
      local_user.local_user.local_site_id,
      context,
      DateTime::<Utc>::MAX_UTC,
    )?;
    let form = LoginTokenCreateForm {
      token: token.clone(),
      user_id,
      ip: None,
      ip_address: None,
      user_agent: None,
      feed_only: true,
    };
    LoginToken::create(pool, &form).await?;
    Ok(token)
  }
}

#[cfg(test)]
mod tests {

  use crate::{claims::Claims, context::LemmyContext};
  use actix_web::test::TestRequest;
  use ipnet::IpNet;
  use lemmy_db_schema::source::{
    instance::Instance,
    local_user::{LocalUser, LocalUserInsertForm},
    login_token::LoginToken,
    person::{Person, PersonInsertForm},
  };
  use lemmy_diesel_utils::traits::Crud;
  use lemmy_utils::error::LemmyResult;
  use pretty_assertions::assert_eq;
  use serial_test::serial;

  #[tokio::test]
  #[serial]
  async fn test_should_not_validate_user_token_after_password_change() -> LemmyResult<()> {
    let context = LemmyContext::init_test_context().await;
    let pool = &mut context.pool();

    let inserted_instance = Instance::read_or_create(pool, "my_domain.tld").await?;

    let new_person = PersonInsertForm::test_form(inserted_instance.id, "Gerry9812");

    let inserted_person = Person::create(pool, &new_person).await?;

    let local_user_form = LocalUserInsertForm::test_form(inserted_person.id);

    let inserted_local_user = LocalUser::create(pool, &local_user_form, vec![]).await?;

    let req = TestRequest::default().to_http_request();
    let jwt = Claims::generate(inserted_local_user.id, None, req, &context).await?;

    let valid = Claims::validate(&jwt, &context, false, None).await;
    assert!(valid.is_ok());

    let num_deleted = Person::delete(pool, inserted_person.id).await?;
    assert_eq!(1, num_deleted);

    Instance::delete(pool, inserted_instance.id).await?;

    Ok(())
  }

  #[tokio::test]
  #[serial]
  async fn test_login_token_stores_normalized_ip() -> LemmyResult<()> {
    let context = LemmyContext::init_test_context().await;
    let pool = &mut context.pool();
    let instance = Instance::read_or_create(pool, "login-ip.example").await?;
    let person = Person::create(
      pool,
      &PersonInsertForm::test_form(instance.id, "login_ip_user"),
    )
    .await?;
    let local_user =
      LocalUser::create(pool, &LocalUserInsertForm::test_form(person.id), vec![]).await?;

    let req = TestRequest::default()
      .peer_addr("203.0.113.7:443".parse().unwrap())
      .to_http_request();
    Claims::generate(local_user.id, None, req, &context).await?;

    let token = LoginToken::list_recent(pool, local_user.id, 1)
      .await?
      .into_iter()
      .next()
      .expect("login token");
    assert_eq!(Some("203.0.113.7".to_string()), token.ip);
    assert_eq!(Some("203.0.113.7/32".parse::<IpNet>()?), token.ip_address);

    Person::delete(pool, person.id).await?;
    Instance::delete(pool, instance.id).await?;
    Ok(())
  }
}
