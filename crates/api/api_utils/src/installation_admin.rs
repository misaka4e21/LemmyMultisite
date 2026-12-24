use crate::context::LemmyContext;
use actix_web::{
  FromRequest, HttpRequest, dev::Payload, error::ErrorUnauthorized, http::header::Header,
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
  pub async fn authenticate(
    req: &HttpRequest,
    context: &LemmyContext,
  ) -> LemmyResult<Option<Self>> {
    let Ok(header) = Authorization::<Bearer>::parse(req) else {
      return Ok(None);
    };
    let claims = InstallationAdminClaims::validate(header.as_ref().token(), context)?;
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
  use actix_web::test::TestRequest;
  use lemmy_db_schema::source::installation_admin_session::InstallationAdminSessionInsertForm;
  use lemmy_utils::error::LemmyResult;
  use uuid::Uuid;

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

    InstallationAdminSession::revoke(&mut context.pool(), &jti).await?;
    let after = InstallationAdminAuth::authenticate(&req, &context).await?;
    assert!(after.is_none());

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
