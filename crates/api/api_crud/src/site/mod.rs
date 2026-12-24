use lemmy_email::installation_settings::{validate_smtp_connection, validate_smtp_from_address};
use lemmy_db_schema_file::enums::{ListingType, RegistrationMode};
use lemmy_utils::error::{LemmyErrorType, LemmyResult};

pub mod create;
pub mod read;
pub mod update;

/// Validate optional per-site generic file upload policy values.
pub fn file_upload_policy_check(
  max_size_bytes: Option<i64>,
  allowed_mime_types: Option<&[String]>,
) -> LemmyResult<()> {
  if max_size_bytes.is_some_and(|size| size <= 0) {
    return Err(LemmyErrorType::InvalidFileUploadPolicy.into());
  }
  if allowed_mime_types.is_some_and(|types| {
    types.iter().any(|value| match value.parse::<mime::Mime>() {
      Ok(parsed) => value != parsed.essence_str() || value.contains('*'),
      Err(_) => true,
    })
  }) {
    return Err(LemmyErrorType::InvalidFileUploadPolicy.into());
  }
  Ok(())
}

/// Checks whether the default post listing type is valid for a site.
pub fn site_default_post_listing_type_check(
  default_post_listing_type: &Option<ListingType>,
) -> LemmyResult<()> {
  if let Some(listing_type) = default_post_listing_type {
    // Dont allow Subscribed or ModeratorView as default listing type
    if [ListingType::Subscribed, ListingType::ModeratorView].contains(listing_type) {
      Err(LemmyErrorType::InvalidDefaultPostListingType.into())
    } else {
      Ok(())
    }
  } else {
    Ok(())
  }
}

/// Validate optional per-site SMTP overrides. Empty values clear the override.
pub fn site_smtp_settings_check(
  smtp_connection: Option<&str>,
  smtp_from_address: Option<&str>,
) -> LemmyResult<()> {
  if let Some(connection) = smtp_connection.filter(|value| !value.is_empty()) {
    validate_smtp_connection(connection)?;
  }
  if let Some(address) = smtp_from_address.filter(|value| !value.is_empty()) {
    validate_smtp_from_address(address)?;
  }
  Ok(())
}

/// Checks whether the application question and registration mode align.
pub fn application_question_check(
  current_application_question: &Option<String>,
  new_application_question: &Option<String>,
  registration_mode: RegistrationMode,
) -> LemmyResult<()> {
  let has_no_question: bool =
    current_application_question.is_none() && new_application_question.is_none();
  let is_nullifying_question: bool = new_application_question == &Some(String::new());

  if registration_mode == RegistrationMode::RequireApplication
    && (has_no_question || is_nullifying_question)
  {
    Err(LemmyErrorType::ApplicationQuestionRequired.into())
  } else {
    Ok(())
  }
}

fn not_zero(val: Option<i32>) -> Option<i32> {
  match val {
    Some(0) => None,
    v => v,
  }
}

#[cfg(test)]
mod tests {

  use crate::site::{
    application_question_check, not_zero, site_default_post_listing_type_check,
    site_smtp_settings_check,
  };
  use lemmy_db_schema_file::enums::{ListingType, RegistrationMode};

  #[test]
  fn test_site_default_post_listing_type_check() {
    assert!(site_default_post_listing_type_check(&None::<ListingType>).is_ok());
    assert!(site_default_post_listing_type_check(&Some(ListingType::All)).is_ok());
    assert!(site_default_post_listing_type_check(&Some(ListingType::Local)).is_ok());
    assert!(site_default_post_listing_type_check(&Some(ListingType::Subscribed)).is_err());
  }

  #[test]
  fn test_application_question_check() {
    assert!(
      application_question_check(
        &Some(String::from("q")),
        &Some(String::new()),
        RegistrationMode::RequireApplication
      )
      .is_err(),
      "Expected application to be invalid because an application is required, current question: {:?}, new question: {:?}",
      "q",
      String::new(),
    );
    assert!(
      application_question_check(&None, &None, RegistrationMode::RequireApplication).is_err(),
      "Expected application to be invalid because an application is required, current question: {:?}, new question: {:?}",
      None::<String>,
      None::<String>
    );

    assert!(
      application_question_check(&None, &None, RegistrationMode::Open).is_ok(),
      "Expected application to be valid because no application required, current question: {:?}, new question: {:?}, mode: {:?}",
      None::<String>,
      None::<String>,
      RegistrationMode::Open
    );
    assert!(
      application_question_check(
        &None,
        &Some(String::from("q")),
        RegistrationMode::RequireApplication
      )
      .is_ok(),
      "Expected application to be valid because new application provided, current question: {:?}, new question: {:?}, mode: {:?}",
      None::<String>,
      Some(String::from("q")),
      RegistrationMode::RequireApplication
    );
    assert!(
      application_question_check(
        &Some(String::from("q")),
        &None,
        RegistrationMode::RequireApplication
      )
      .is_ok(),
      "Expected application to be valid because application existed, current question: {:?}, new question: {:?}, mode: {:?}",
      Some(String::from("q")),
      None::<String>,
      RegistrationMode::RequireApplication
    );
  }

  #[test]
  fn test_not_zero() {
    assert_eq!(None, not_zero(None));
    assert_eq!(None, not_zero(Some(0)));
    assert_eq!(Some(5), not_zero(Some(5)));
  }

  #[test]
  fn test_site_smtp_settings_check() {
    assert!(
      site_smtp_settings_check(
        Some("smtps://user:pass@mail.example:465"),
        Some("noreply@example.com"),
      )
      .is_ok()
    );
    assert!(site_smtp_settings_check(Some(""), Some("")).is_ok());
    assert!(site_smtp_settings_check(Some("not-a-smtp-url"), None).is_err());
    assert!(site_smtp_settings_check(None, Some("not-an-email")).is_err());
  }
}
