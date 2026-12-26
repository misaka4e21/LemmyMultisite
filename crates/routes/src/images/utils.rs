use actix_web::{
  HttpRequest,
  http::Method,
  web::Data,
};
use http::HeaderValue;
use lemmy_api_utils::{context::LemmyContext, request::delete_queued_image_alias};
use lemmy_db_schema::source::media::MediaReference;
use lemmy_db_schema_file::{PersonId, newtypes::LocalSiteId};
use lemmy_diesel_utils::dburl::DbUrl;
use lemmy_utils::REQWEST_TIMEOUT;
use reqwest_middleware::RequestBuilder;
use url::Url;

const ALLOWED_FORWARDED_HEADERS: &[&str] =
  &["range", "if-none-match", "if-modified-since", "if-range"];

fn is_allowed_forwarded_header(name: &str) -> bool {
  ALLOWED_FORWARDED_HEADERS.contains(&name)
}

pub(super) fn adapt_request(
  request: &HttpRequest,
  url: String,
  context: &LemmyContext,
) -> RequestBuilder {
  let client_request = context
    .pictrs_client()
    .request(convert_method(request.method()), url)
    .timeout(REQWEST_TIMEOUT);

  request
    .headers()
    .iter()
    .fold(client_request, |client_req, (key, value)| {
      if is_allowed_forwarded_header(key.as_str()) {
        // TODO: remove as_str and as_bytes conversions after actix-web upgrades to http 1.0
        client_req.header(key.as_str(), value.as_bytes())
      } else {
        client_req
      }
    })
}

// TODO: remove these conversions after actix-web upgrades to http 1.0
#[expect(clippy::expect_used)]
pub(super) fn convert_method(method: &Method) -> http::Method {
  http::Method::from_bytes(method.as_str().as_bytes()).expect("method can be converted")
}

pub(super) fn convert_header<'a>(
  name: &'a http::HeaderName,
  value: &'a HeaderValue,
) -> (&'a str, &'a [u8]) {
  (name.as_str(), value.as_bytes())
}

/// When adding a new avatar, banner or similar image, delete the old one.
///
/// Deletion is best-effort: errors are logged but do not block the new upload or
/// the field update, so an already-removed or untracked old image is harmless.
pub(super) async fn delete_old_image(
  old_image: &Option<DbUrl>,
  new_image: Option<&Url>,
  local_site_id: LocalSiteId,
  person_id: PersonId,
  context: &Data<LemmyContext>,
) {
  let Some(old_image) = old_image else {
    return;
  };
  let Some(old_alias) = old_image.as_str().split('/').next_back() else {
    return;
  };
  if let Some(new_image) = new_image {
    let new_alias = new_image
      .path_segments()
      .and_then(|mut segments| segments.next_back());
    if new_alias == Some(old_alias) {
      return;
    }
  }

  match MediaReference::delete_for_site_and_user(
    &mut context.pool(),
    old_alias,
    local_site_id,
    person_id,
  )
  .await
  {
    Ok(delete_object) => {
      if delete_object
        && let Err(error) = delete_queued_image_alias(old_alias, context).await
      {
        tracing::warn!("failed to delete old image {old_alias}: {error}");
      }
    }
    Err(error) => {
      tracing::warn!("failed to remove old image reference {old_alias}: {error}");
    }
  }
}

#[cfg(test)]
mod tests {
  use super::is_allowed_forwarded_header;

  #[test]
  fn media_backend_receives_only_cache_and_range_headers() {
    for name in ["range", "if-none-match", "if-modified-since", "if-range"] {
      assert!(is_allowed_forwarded_header(name));
    }
    for name in [
      "authorization",
      "cookie",
      "host",
      "accept-encoding",
      "x-forwarded-for",
    ] {
      assert!(!is_allowed_forwarded_header(name));
    }
  }
}
