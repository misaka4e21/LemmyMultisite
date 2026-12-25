use crate::context::LemmyContext;
use actix_web::{
  FromRequest, HttpRequest,
  cookie_0_18::{Cookie, SameSite, time::Duration as CookieDuration},
  dev::Payload,
  error::ErrorUnauthorized,
  http::header::{AUTHORIZATION, Header},
};
use actix_web_httpauth::headers::authorization::{Authorization, Bearer};
use chrono::{Duration, Utc};
use jsonwebtoken::{DecodingKey, EncodingKey, Header as JwtHeader, Validation, decode, encode};
use lemmy_db_schema::source::{
  installation_admin::InstallationAdmin, installation_admin_session::InstallationAdminSession,
};
use lemmy_diesel_utils::sensitive::SensitiveString;
use lemmy_utils::error::{LemmyErrorType, LemmyResult};
use serde::{Deserialize, Serialize};
use std::{future::Future, pin::Pin};

pub const INSTALLATION_ADMIN_SCOPE: &str = "installation_admin";
pub const INSTALLATION_ADMIN_ISSUER: &str = "lemmy-installation";
pub const INSTALLATION_ADMIN_SESSION_DAYS: i64 = 1;
pub const INSTALLATION_ADMIN_COOKIE_NAME: &str = "installation_admin_jwt";
pub const INSTALLATION_ADMIN_COOKIE_PATH: &str = "/api/v4/installation";

pub fn installation_admin_cookie(token: &str, secure: bool) -> Cookie<'static> {
  Cookie::build((INSTALLATION_ADMIN_COOKIE_NAME, token.to_string()))
    .path(INSTALLATION_ADMIN_COOKIE_PATH)
    .http_only(true)
    .same_site(SameSite::Lax)
    .secure(secure)
    .max_age(CookieDuration::days(INSTALLATION_ADMIN_SESSION_DAYS))
    .build()
}

pub fn remove_installation_admin_cookie(secure: bool) -> Cookie<'static> {
  Cookie::build((INSTALLATION_ADMIN_COOKIE_NAME, ""))
    .path(INSTALLATION_ADMIN_COOKIE_PATH)
    .http_only(true)
    .same_site(SameSite::Lax)
    .secure(secure)
    .max_age(CookieDuration::ZERO)
    .build()
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct InstallationAdminClaims {
  pub sub: String,
  pub jti: String,
  pub iss: String,
  pub iat: i64,
  pub exp: i64,
  pub scope: String,
}

impl InstallationAdminClaims {
  pub fn generate(id: i64, jti: String, context: &LemmyContext) -> LemmyResult<SensitiveString> {
    let now = Utc::now();
    let claims = Self {
      sub: id.to_string(),
      jti,
      iss: INSTALLATION_ADMIN_ISSUER.to_string(),
      iat: now.timestamp(),
      exp: (now + Duration::days(INSTALLATION_ADMIN_SESSION_DAYS)).timestamp(),
      scope: INSTALLATION_ADMIN_SCOPE.to_string(),
    };
    let key = EncodingKey::from_secret(context.secret().jwt_secret.as_ref())?;
    Ok(encode(&JwtHeader::default(), &claims, &key)?.into())
  }

  pub fn validate(jwt: &str, context: &LemmyContext) -> LemmyResult<Self> {
    let key = DecodingKey::from_secret(context.secret().jwt_secret.as_ref())
      .map_err(|_error| LemmyErrorType::NotLoggedIn)?;
    let claims = decode::<Self>(jwt, &key, &Validation::default())
      .map_err(|_error| LemmyErrorType::NotLoggedIn)?
      .claims;
    if claims.scope != INSTALLATION_ADMIN_SCOPE || claims.iss != INSTALLATION_ADMIN_ISSUER {
      return Err(LemmyErrorType::NotLoggedIn.into());
    }
    Ok(claims)
  }
}

#[derive(Debug, Clone)]
pub struct InstallationAdminAuth {
  pub id: i64,
  pub username: String,
  pub jti: String,
}

impl InstallationAdminAuth {
  fn token_from_request(req: &HttpRequest) -> Option<String> {
    if req.headers().contains_key(AUTHORIZATION) {
      return Authorization::<Bearer>::parse(req)
        .ok()
        .map(|header| header.as_ref().token().to_string());
    }
    req
      .cookie_0_18(INSTALLATION_ADMIN_COOKIE_NAME)
      .map(|cookie| cookie.value().to_string())
  }

  pub async fn authenticate(
    req: &HttpRequest,
    context: &LemmyContext,
  ) -> LemmyResult<Option<Self>> {
    let Some(token) = Self::token_from_request(req) else {
      return Ok(None);
    };
    let claims = InstallationAdminClaims::validate(&token, context)?;
    let admin_id: i64 = claims.sub.parse()?;
    let session = InstallationAdminSession::read_active(&mut context.pool(), &claims.jti).await?;
    let Some(session) = session else {
      return Ok(None);
    };
    if session.admin_id != admin_id {
      return Ok(None);
    }
    let admin = InstallationAdmin::read(&mut context.pool(), admin_id)
      .await
      .map_err(|_error| LemmyErrorType::NotLoggedIn)?;
    Ok(Some(Self {
      id: admin.id,
      username: admin.username,
      jti: claims.jti,
    }))
  }
}

impl FromRequest for InstallationAdminAuth {
  type Error = actix_web::Error;
  type Future = Pin<Box<dyn Future<Output = Result<Self, Self::Error>>>>;

  fn from_request(req: &HttpRequest, _payload: &mut Payload) -> Self::Future {
    let req = req.clone();
    Box::pin(async move {
      let Some(context) = req.app_data::<actix_web::web::Data<LemmyContext>>() else {
        return Err(ErrorUnauthorized("context missing"));
      };
      let value = Self::authenticate(&req, context.as_ref())
        .await
        .map_err(|_error| ErrorUnauthorized("installation admin login required"))?;
      value.ok_or_else(|| ErrorUnauthorized("installation admin login required"))
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::utils::{AUTH_COOKIE_NAME, read_auth_token};
  use actix_web::test::TestRequest;
  use lemmy_db_schema::source::installation_admin_session::InstallationAdminSessionInsertForm;
  use lemmy_utils::error::LemmyResult;
  use uuid::Uuid;

  #[test]
  fn installation_admin_cookie_attributes() {
    let secure = installation_admin_cookie("token", true);
    assert_eq!(secure.name(), INSTALLATION_ADMIN_COOKIE_NAME);
    assert_eq!(secure.value(), "token");
    assert_eq!(secure.path(), Some(INSTALLATION_ADMIN_COOKIE_PATH));
    assert_eq!(secure.domain(), None);
    assert_eq!(secure.http_only(), Some(true));
    assert_eq!(secure.same_site(), Some(SameSite::Lax));
    assert_eq!(secure.secure(), Some(true));
    assert_eq!(
      secure.max_age(),
      Some(CookieDuration::days(INSTALLATION_ADMIN_SESSION_DAYS))
    );

    let insecure = installation_admin_cookie("token", false);
    assert_eq!(insecure.secure(), Some(false));

    let removal = remove_installation_admin_cookie(true);
    assert_eq!(removal.name(), INSTALLATION_ADMIN_COOKIE_NAME);
    assert_eq!(removal.value(), "");
    assert_eq!(removal.path(), Some(INSTALLATION_ADMIN_COOKIE_PATH));
    assert_eq!(removal.domain(), None);
    assert_eq!(removal.http_only(), Some(true));
    assert_eq!(removal.same_site(), Some(SameSite::Lax));
    assert_eq!(removal.secure(), Some(true));
    assert_eq!(removal.max_age(), Some(CookieDuration::ZERO));
  }

  #[tokio::test]
  async fn installation_admin_claims_round_trip() -> LemmyResult<()> {
    let context = LemmyContext::init_test_context().await;
    let token = InstallationAdminClaims::generate(42, "session-id".to_string(), &context)?;
    let claims = InstallationAdminClaims::validate(&token, &context)?;
    assert_eq!(claims.sub, "42");
    assert_eq!(claims.jti, "session-id");
    assert!(
      crate::claims::Claims::validate(&token, &context, false, None)
        .await
        .is_err()
    );

    let expired = InstallationAdminClaims {
      exp: Utc::now().timestamp() - 3600,
      ..claims.clone()
    };
    let key = EncodingKey::from_secret(context.secret().jwt_secret.as_ref())?;
    let expired_token: SensitiveString = encode(&JwtHeader::default(), &expired, &key)?.into();
    assert!(InstallationAdminClaims::validate(&expired_token, &context).is_err());

    let wrong_scope = InstallationAdminClaims {
      scope: "site".to_string(),
      ..claims
    };
    let wrong_scope_token: SensitiveString =
      encode(&JwtHeader::default(), &wrong_scope, &key)?.into();
    assert!(InstallationAdminClaims::validate(&wrong_scope_token, &context).is_err());
    Ok(())
  }

  #[tokio::test]
  #[serial_test::serial]
  async fn installation_admin_auth_uses_live_session() -> LemmyResult<()> {
    let context = LemmyContext::init_test_context().await;
    let suffix = Uuid::new_v4().simple().to_string();
    let admin = InstallationAdmin::create(
      &mut context.pool(),
      &format!("auth_admin_{suffix}"),
      "valid-password",
    )
    .await?;
    let jti = Uuid::new_v4().to_string();
    InstallationAdminSession::create(
      &mut context.pool(),
      &InstallationAdminSessionInsertForm {
        admin_id: admin.id,
        jti: jti.clone(),
        expires_at: Utc::now() + Duration::hours(1),
        ip: None,
        user_agent: None,
      },
    )
    .await?;
    let token = InstallationAdminClaims::generate(admin.id, jti.clone(), &context)?;
    let req = TestRequest::default()
      .insert_header(("Authorization", format!("Bearer {}", &*token)))
      .to_http_request();

    let auth = InstallationAdminAuth::authenticate(&req, &context).await?;
    assert_eq!(auth.map(|a| a.id), Some(admin.id));

    let cookie_req = TestRequest::default()
      .cookie_0_18(installation_admin_cookie(&token, false))
      .to_http_request();
    let cookie_auth = InstallationAdminAuth::authenticate(&cookie_req, &context).await?;
    assert_eq!(cookie_auth.map(|a| a.id), Some(admin.id));

    let invalid_cookie_req = TestRequest::default()
      .cookie_0_18(installation_admin_cookie("invalid-token", false))
      .to_http_request();
    assert!(
      InstallationAdminAuth::authenticate(&invalid_cookie_req, &context)
        .await
        .is_err()
    );

    let invalid_bearer = TestRequest::default()
      .cookie_0_18(installation_admin_cookie(&token, false))
      .insert_header(("Authorization", "Bearer invalid-token"))
      .to_http_request();
    assert!(
      InstallationAdminAuth::authenticate(&invalid_bearer, &context)
        .await
        .is_err()
    );

    let site_cookie_req = TestRequest::default()
      .cookie_0_18(Cookie::new(AUTH_COOKIE_NAME, token.to_string()))
      .to_http_request();
    assert!(
      InstallationAdminAuth::authenticate(&site_cookie_req, &context)
        .await?
        .is_none()
    );

    let installation_cookie_req = TestRequest::default()
      .cookie_0_18(installation_admin_cookie(&token, false))
      .to_http_request();
    assert!(read_auth_token(&installation_cookie_req)?.is_none());

    InstallationAdminSession::revoke(&mut context.pool(), &jti).await?;
    let after = InstallationAdminAuth::authenticate(&req, &context).await?;
    assert!(after.is_none());
    let after_cookie = InstallationAdminAuth::authenticate(&cookie_req, &context).await?;
    assert!(after_cookie.is_none());

    // Deleting an administrator also invalidates its sessions and tokens.
    let deleted_admin = InstallationAdmin::create(
      &mut context.pool(),
      &format!("auth_deleted_{suffix}"),
      "valid-password",
    )
    .await?;
    let deleted_jti = Uuid::new_v4().to_string();
    InstallationAdminSession::create(
      &mut context.pool(),
      &InstallationAdminSessionInsertForm {
        admin_id: deleted_admin.id,
        jti: deleted_jti.clone(),
        expires_at: Utc::now() + Duration::hours(1),
        ip: None,
        user_agent: None,
      },
    )
    .await?;
    let deleted_token = InstallationAdminClaims::generate(deleted_admin.id, deleted_jti, &context)?;
    let deleted_req = TestRequest::default()
      .insert_header(("Authorization", format!("Bearer {}", &*deleted_token)))
      .to_http_request();
    InstallationAdmin::delete(&mut context.pool(), deleted_admin.id).await?;
    assert!(
      InstallationAdminAuth::authenticate(&deleted_req, &context)
        .await?
        .is_none()
    );
    InstallationAdmin::delete(&mut context.pool(), admin.id).await?;
    Ok(())
  }
}
