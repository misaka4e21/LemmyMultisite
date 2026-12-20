use super::oauth_tenant_tests::site_context;
use crate::local_user::{
  ban_person::ban_from_site, change_password_after_reset::change_password_after_reset,
  login::login, verify_email::verify_email,
};
use actix_web::{test::TestRequest, web::Json};
use lemmy_api_utils::{
  claims::Claims, context::LemmyContext, tenant::TenantContext, utils::local_user_view_from_jwt,
};
use lemmy_db_schema::{
  impls::password::verify_password,
  source::{
    email_verification::{EmailVerification, EmailVerificationForm},
    instance::{InstanceActions, InstanceBanForm},
    local_site::{LocalSite, LocalSiteUpdateForm},
    local_user::{LocalUser, LocalUserInsertForm},
    login_token::LoginToken,
    password_reset_request::PasswordResetRequest,
    person::{Person, PersonInsertForm},
  },
  test_data::TestData,
  traits::Bannable,
};
use lemmy_db_schema_file::enums::RegistrationMode;
use lemmy_db_views_local_user::LocalUserView;
use lemmy_db_views_person::api::BanPerson;
use lemmy_db_views_site::api::{ChangePasswordAfterReset, Login, LoginResponse, VerifyEmail};
use lemmy_diesel_utils::traits::Crud;
use lemmy_utils::error::{LemmyErrorType, LemmyResult};
use serial_test::serial;

async fn prepare_site(
  pool: &mut lemmy_diesel_utils::connection::DbPool<'_>,
  data: &TestData,
) -> LemmyResult<()> {
  LocalSite::update(
    pool,
    data.local_site.id,
    &LocalSiteUpdateForm {
      site_setup: Some(false),
      email_verification_required: Some(false),
      registration_mode: Some(RegistrationMode::Open),
      ..Default::default()
    },
  )
  .await?;
  Ok(())
}

async fn create_local_user(
  pool: &mut lemmy_diesel_utils::connection::DbPool<'_>,
  data: &TestData,
  name: &str,
  password: Option<&str>,
  admin: bool,
  email_verified: bool,
) -> LemmyResult<LocalUserView> {
  let person = Person::create(
    pool,
    &PersonInsertForm {
      origin_local_site_id: Some(data.local_site.id),
      ..PersonInsertForm::test_form(data.instance.id, name)
    },
  )
  .await?;
  let local_user = LocalUser::create(
    pool,
    &LocalUserInsertForm {
      local_site_id: data.local_site.id,
      password_encrypted: password.map(ToString::to_string),
      email: Some(format!("{name}@example.com")),
      email_verified: Some(email_verified),
      accepted_application: Some(true),
      admin: Some(admin),
      ..LocalUserInsertForm::test_form(person.id)
    },
    vec![],
  )
  .await?;
  LocalUserView::read(pool, local_user.id).await
}

async fn call_login(
  context: &actix_web::web::Data<LemmyContext>,
  tenant: &TenantContext,
  username: &str,
  password: &str,
) -> LemmyResult<Json<LoginResponse>> {
  login(
    Json(Login {
      username_or_email: username.to_string().into(),
      password: password.to_string().into(),
      ..Default::default()
    }),
    TestRequest::default().to_http_request(),
    context.clone(),
    tenant.clone(),
  )
  .await
}

#[actix_web::test]
#[serial]
async fn site_login_hides_account_existence_and_rejects_banned_accounts() -> LemmyResult<()> {
  let base = LemmyContext::init_test_context().await;
  let pool = &mut base.pool();
  let data = TestData::create(pool).await?;
  prepare_site(pool, &data).await?;
  let (context, tenant) = site_context(&base, data.local_site.id).await?;
  let web_context = actix_web::web::Data::new(context.app_data().clone());
  let suffix = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default() % 1_000_000;

  let user = create_local_user(
    pool,
    &data,
    &format!("lu{suffix}"),
    Some("correct_password"),
    false,
    true,
  )
  .await?;
  let oauth_user =
    create_local_user(pool, &data, &format!("ou{suffix}"), None, false, true).await?;
  let banned_user = create_local_user(
    pool,
    &data,
    &format!("bu{suffix}"),
    Some("correct_password"),
    false,
    true,
  )
  .await?;
  InstanceActions::ban(
    pool,
    &InstanceBanForm::new(banned_user.person.id, data.instance.id, None),
  )
  .await?;

  let unknown_error = call_login(&web_context, &tenant, "missing_login_user", "wrong")
    .await
    .err()
    .expect("unknown user login must fail");
  assert_eq!(LemmyErrorType::IncorrectLogin, unknown_error.error_type);

  let oauth_error = call_login(&web_context, &tenant, &oauth_user.person.name, "wrong")
    .await
    .err()
    .expect("oauth-only login must fail");
  assert_eq!(LemmyErrorType::IncorrectLogin, oauth_error.error_type);

  let wrong_error = call_login(&web_context, &tenant, &user.person.name, "wrong")
    .await
    .err()
    .expect("wrong password must fail");
  assert_eq!(LemmyErrorType::IncorrectLogin, wrong_error.error_type);

  let banned_wrong = call_login(&web_context, &tenant, &banned_user.person.name, "wrong")
    .await
    .err()
    .expect("banned wrong password must fail");
  assert_eq!(LemmyErrorType::IncorrectLogin, banned_wrong.error_type);

  let banned_correct = call_login(
    &web_context,
    &tenant,
    &banned_user.person.name,
    "correct_password",
  )
  .await
  .err()
  .expect("banned correct password must fail");
  assert_eq!(LemmyErrorType::SiteBan, banned_correct.error_type);
  assert!(
    LoginToken::list(pool, banned_user.local_user.id)
      .await?
      .is_empty()
  );

  let success = call_login(&web_context, &tenant, &user.person.name, "correct_password").await?;
  assert!(success.0.jwt.is_some());

  data.delete(pool).await
}

#[actix_web::test]
#[serial]
async fn site_ban_invalidates_sessions_and_blocks_login() -> LemmyResult<()> {
  let base = LemmyContext::init_test_context().await;
  let pool = &mut base.pool();
  let data = TestData::create(pool).await?;
  prepare_site(pool, &data).await?;
  let (context, tenant) = site_context(&base, data.local_site.id).await?;
  let web_context = actix_web::web::Data::new(context.app_data().clone());
  let suffix = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default() % 1_000_000;
  let user = create_local_user(
    pool,
    &data,
    &format!("bnu{suffix}"),
    Some("correct_password"),
    false,
    true,
  )
  .await?;
  let admin = create_local_user(
    pool,
    &data,
    &format!("bna{suffix}"),
    Some("correct_password"),
    true,
    true,
  )
  .await?;

  let jwt = call_login(&web_context, &tenant, &user.person.name, "correct_password")
    .await?
    .0
    .jwt
    .expect("login jwt")
    .to_string();
  let feed_jwt = Claims::get_or_generate_feed_only(user.local_user.id, context.app_data())
    .await?
    .to_string();
  assert!(
    local_user_view_from_jwt(&jwt, context.app_data(), false, Some(data.local_site.id))
      .await
      .is_ok()
  );
  assert!(
    local_user_view_from_jwt(
      &feed_jwt,
      context.app_data(),
      true,
      Some(data.local_site.id)
    )
    .await
    .is_ok()
  );

  ban_from_site(
    Json(BanPerson {
      person_id: user.person.id,
      ban: true,
      remove_or_restore_data: None,
      reason: "ban test".into(),
      expires_at: None,
    }),
    context.clone(),
    admin.clone(),
  )
  .await?;
  assert!(
    local_user_view_from_jwt(&jwt, context.app_data(), false, Some(data.local_site.id))
      .await
      .is_err()
  );
  assert!(
    local_user_view_from_jwt(
      &feed_jwt,
      context.app_data(),
      true,
      Some(data.local_site.id)
    )
    .await
    .is_err()
  );
  assert!(LoginToken::list(pool, user.local_user.id).await?.is_empty());
  let blocked_login = call_login(&web_context, &tenant, &user.person.name, "correct_password")
    .await
    .err()
    .expect("banned login must fail");
  assert_eq!(LemmyErrorType::SiteBan, blocked_login.error_type);

  ban_from_site(
    Json(BanPerson {
      person_id: user.person.id,
      ban: false,
      remove_or_restore_data: None,
      reason: "unban test".into(),
      expires_at: None,
    }),
    context.clone(),
    admin,
  )
  .await?;
  assert!(
    local_user_view_from_jwt(&jwt, context.app_data(), false, Some(data.local_site.id))
      .await
      .is_err()
  );
  let new_login = call_login(&web_context, &tenant, &user.person.name, "correct_password").await?;
  assert!(new_login.0.jwt.is_some());

  data.delete(pool).await
}

#[actix_web::test]
#[serial]
async fn reset_and_verification_tokens_are_site_bound() -> LemmyResult<()> {
  let base = LemmyContext::init_test_context().await;
  let pool = &mut base.pool();
  let first = TestData::create(pool).await?;
  let second = TestData::create(pool).await?;
  prepare_site(pool, &first).await?;
  prepare_site(pool, &second).await?;
  let (first_context, first_tenant) = site_context(&base, first.local_site.id).await?;
  let (second_context, second_tenant) = site_context(&base, second.local_site.id).await?;
  let first_web = actix_web::web::Data::new(first_context.app_data().clone());
  let second_web = actix_web::web::Data::new(second_context.app_data().clone());
  let suffix = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default() % 1_000_000;
  let user = create_local_user(
    pool,
    &first,
    &format!("ru{suffix}"),
    Some("old_valid_password"),
    false,
    true,
  )
  .await?;

  let old_jwt = call_login(
    &first_web,
    &first_tenant,
    &user.person.name,
    "old_valid_password",
  )
  .await?
  .0
  .jwt
  .expect("old login jwt")
  .to_string();
  let reset_token = format!("reset-token-{suffix}");
  PasswordResetRequest::create(pool, user.local_user.id, reset_token.clone()).await?;
  let token_count_before = LoginToken::list(pool, user.local_user.id).await?.len();

  assert!(
    change_password_after_reset(
      Json(ChangePasswordAfterReset {
        token: reset_token.clone().into(),
        password: "new_valid_password".to_string().into(),
        password_verify: "new_valid_password".to_string().into(),
      }),
      second_web.clone(),
      second_tenant.clone(),
    )
    .await
    .is_err()
  );
  assert_eq!(
    token_count_before,
    LoginToken::list(pool, user.local_user.id).await?.len()
  );
  let stored_hash = user
    .local_user
    .password_encrypted
    .as_ref()
    .expect("stored password")
    .clone()
    .into_inner();
  assert!(verify_password("old_valid_password", &stored_hash));
  assert!(!verify_password("new_valid_password", &stored_hash));

  change_password_after_reset(
    Json(ChangePasswordAfterReset {
      token: reset_token.into(),
      password: "new_valid_password".to_string().into(),
      password_verify: "new_valid_password".to_string().into(),
    }),
    first_web.clone(),
    first_tenant.clone(),
  )
  .await?;
  assert!(LoginToken::list(pool, user.local_user.id).await?.is_empty());
  assert!(
    local_user_view_from_jwt(
      &old_jwt,
      first_context.app_data(),
      false,
      Some(first.local_site.id)
    )
    .await
    .is_err()
  );
  let old_password_error = call_login(
    &first_web,
    &first_tenant,
    &user.person.name,
    "old_valid_password",
  )
  .await
  .err()
  .expect("old password must fail");
  assert_eq!(
    LemmyErrorType::IncorrectLogin,
    old_password_error.error_type
  );
  assert!(
    call_login(
      &first_web,
      &first_tenant,
      &user.person.name,
      "new_valid_password"
    )
    .await
    .is_ok()
  );

  let verify_user = create_local_user(
    pool,
    &first,
    &format!("vu{suffix}"),
    Some("valid_password"),
    false,
    false,
  )
  .await?;
  let verify_token = format!("verify-token-{suffix}");
  EmailVerification::create(
    pool,
    &EmailVerificationForm {
      local_user_id: verify_user.local_user.id,
      email: "verified@example.com".into(),
      verification_token: verify_token.clone(),
    },
  )
  .await?;
  let original_email = verify_user.local_user.email.clone();
  assert!(
    verify_email(
      Json(VerifyEmail {
        token: verify_token.clone(),
      }),
      second_web,
      second_tenant,
    )
    .await
    .is_err()
  );
  let unchanged = LocalUserView::read(pool, verify_user.local_user.id)
    .await?
    .local_user;
  assert!(!unchanged.email_verified);
  assert_eq!(original_email, unchanged.email);

  verify_email(
    Json(VerifyEmail {
      token: verify_token,
    }),
    first_web,
    first_tenant,
  )
  .await?;
  let verified = LocalUserView::read(pool, verify_user.local_user.id)
    .await?
    .local_user;
  assert!(verified.email_verified);
  assert_eq!(Some("verified@example.com"), verified.email.as_deref());

  first.delete(pool).await?;
  second.delete(pool).await
}
