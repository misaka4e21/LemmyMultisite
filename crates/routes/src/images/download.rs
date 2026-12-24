use super::utils::{adapt_request, convert_header};
use crate::protected_media::{has_unprotected_media_reference, media_reference_has_access};
use actix_web::{
  HttpRequest, HttpResponse, HttpResponseBuilder, Responder,
  body::{BodyStream, BoxBody},
  http::{
    StatusCode,
    header::{CACHE_CONTROL, CONTENT_DISPOSITION, HeaderValue},
  },
  web::{Data, *},
};
use lemmy_api_utils::{
  context::LemmyContext, request::validate_public_url, tenant::TenantContext,
};
use lemmy_db_schema::source::{
  images::RemoteImage,
  local_site::LocalSite,
  media::{MediaObject, MediaReference},
};
use lemmy_db_views_local_image::api::{ImageGetParams, ImageProxyParams};
use lemmy_db_views_local_user::LocalUserView;
use lemmy_utils::error::{LemmyErrorExt, LemmyErrorType, LemmyResult};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use std::str::FromStr;
use strum::{Display, EnumString};
use url::Url;

const MAX_PROXY_URL_UNWRAP_DEPTH: usize = 4;
const ALLOWED_IMAGE_RESPONSE_HEADERS: &[&str] = &[
  "content-type",
  "content-length",
  "content-range",
  "accept-ranges",
  "etag",
  "last-modified",
];

pub async fn get_image(
  filename: Path<String>,
  Query(params): Query<ImageGetParams>,
  req: HttpRequest,
  local_user_view: Option<LocalUserView>,
  context: Data<LemmyContext>,
  tenant: TenantContext,
) -> LemmyResult<HttpResponse> {
  let local_site = tenant.local_site();
  if is_auth_required(local_user_view.as_ref(), local_site) {
    return Ok(HttpResponse::Unauthorized().finish());
  }
  validate_image_max_size(params.max_size, local_site)?;

  let name = filename.into_inner();

  let Some(media) = MediaObject::read_by_alias(&mut context.pool(), &name).await? else {
    return Err(LemmyErrorType::NotFound.into());
  };
  let mut pool = context.pool();
  let references =
    MediaReference::list_for_site_and_media(&mut pool, local_site.id, media.id).await?;
  if references.is_empty() {
    return Err(LemmyErrorType::NotFound.into());
  }
  let has_unprotected_reference =
    has_unprotected_media_reference(&mut pool, local_site.id, media.id).await?;
  let is_protected = !has_unprotected_reference;
  if !has_unprotected_reference {
    let mut authorized = false;
    for reference in references {
      if media_reference_has_access(&context, &tenant, local_user_view.as_ref(), reference.id)
        .await?
      {
        authorized = true;
        break;
      }
    }
    if !authorized {
      return Err(LemmyErrorType::NotFound.into());
    }
  }
  let cache_control = image_cache_control(
    local_user_view.is_some(),
    local_site.private_instance,
    is_protected,
  );

  // If there are no query params, the URL is original
  let pictrs_url = context.settings().pictrs()?.url;
  // Encode filename to avoid pictrs path/query injection
  let encoded_name = utf8_percent_encode(&name, NON_ALPHANUMERIC).to_string();
  let processed_url = if params.file_type.is_none() && params.max_size.is_none() {
    format!("{}image/original/{}", pictrs_url, encoded_name)
  } else {
    let file_type = file_type(params.file_type, &name).unwrap_or_default();

    let mut url = format!(
      "{}image/process.{}?src={}",
      pictrs_url, file_type, encoded_name
    );

    if let Some(size) = params.max_size {
      url = format!("{url}&thumbnail={size}",);
    }
    url
  };

  do_get_image(processed_url, req, &context, Some(name), cache_control).await
}

pub async fn image_proxy(
  Query(params): Query<ImageProxyParams>,
  req: HttpRequest,
  local_user_view: Option<LocalUserView>,
  context: Data<LemmyContext>,
  tenant: TenantContext,
) -> LemmyResult<Either<HttpResponse<()>, HttpResponse<BoxBody>>> {
  let local_site = tenant.local_site();
  if is_auth_required(local_user_view.as_ref(), local_site) {
    return Ok(Either::Right(HttpResponse::Unauthorized().finish()));
  }
  validate_image_max_size(params.max_size, local_site)?;

  let url = Url::parse(&params.url)?;
  if !matches!(url.scheme(), "http" | "https") {
    return Err(LemmyErrorType::InvalidUrlScheme.into());
  }
  let encoded_url = utf8_percent_encode(&params.url, NON_ALPHANUMERIC).to_string();

  // Check that url corresponds to a federated image so that this can't be abused as a proxy
  // for arbitrary purposes.
  RemoteImage::validate(&mut context.pool(), url.clone().into()).await?;
  validate_public_url(&url).await?;

  // If the URL is itself a proxy URL from another Lemmy instance (which happens when
  // a federated post's thumbnail_url is re-proxied), unwrap it to get the original image
  // URL for correct filename and file-type derivation.
  let url_for_filename = unwrap_proxy_url(&url);

  let pictrs_config = context.settings().pictrs()?;
  let output_file_type = (params.file_type.is_some() || params.max_size.is_some())
    .then(|| file_type(params.file_type.clone(), url_for_filename.path()).unwrap_or_default());

  let processed_url = if let Some(file_type) = &output_file_type {
    let mut url = format!(
      "{}image/process.{}?proxy={}",
      pictrs_config.url, file_type, encoded_url
    );

    if let Some(size) = params.max_size {
      url = format!("{url}&thumbnail={size}",);
    }
    url
  } else {
    format!("{}image/original?proxy={}", pictrs_config.url, encoded_url)
  };

  let proxy_bypass_domains = tenant
    .local_site()
    .image_proxy_bypass_domains
    .clone()
    .map(|e| e.split(',').map(ToString::to_string).collect::<Vec<_>>())
    .unwrap_or_default();

  let bypass_proxy = proxy_bypass_domains
    .iter()
    .any(|s| url.domain().is_some_and(|d| d == s));
  let cache_control = image_cache_control(
    local_user_view.is_some(),
    local_site.private_instance,
    false,
  );

  if bypass_proxy {
    // Bypass proxy and redirect user to original image
    let mut response = Redirect::to(url.to_string()).respond_to(&req);
    response
      .headers_mut()
      .insert(CACHE_CONTROL, HeaderValue::from_static(cache_control));
    Ok(Either::Left(response))
  } else {
    // Proxy the image data through Lemmy
    let download_filename =
      download_filename_from_url_path(url_for_filename.path(), output_file_type);
    Ok(Either::Right(
      do_get_image(
        processed_url,
        req,
        &context,
        download_filename,
        cache_control,
      )
      .await?,
    ))
  }
}

pub(super) async fn do_get_image(
  url: String,
  req: HttpRequest,
  context: &LemmyContext,
  download_filename: Option<String>,
  cache_control: &'static str,
) -> LemmyResult<HttpResponse> {
  let mut client_req = adapt_request(&req, url, context);

  if let Some(addr) = req.head().peer_addr {
    client_req = client_req.header("X-Forwarded-For", addr.to_string());
  }

  let res = client_req.send().await?;

  if res.status() == http::StatusCode::NOT_FOUND {
    return Ok(HttpResponse::NotFound().finish());
  }

  let mut client_res = HttpResponse::build(StatusCode::from_u16(res.status().as_u16())?);

  for (name, value) in res.headers().iter() {
    if is_allowed_image_response_header(name.as_str()) {
      client_res.insert_header(convert_header(name, value));
    }
  }
  client_res.insert_header((CACHE_CONTROL, cache_control));
  client_res.insert_header(("X-Content-Type-Options", "nosniff"));

  if let Some(download_filename) = &download_filename {
    set_content_disposition(&mut client_res, download_filename);
  }

  let built_response = client_res.body(BodyStream::new(res.bytes_stream()));
  Ok(built_response)
}

/// Private instances require authenticated media access, including when federation is enabled.
fn is_auth_required(local_user_view: Option<&LocalUserView>, local_site: &LocalSite) -> bool {
  local_user_view.is_none() && local_site.private_instance
}

fn validate_image_max_size(max_size: Option<i32>, local_site: &LocalSite) -> LemmyResult<()> {
  if let Some(size) = max_size {
    let max_dimension = local_site
      .image_max_thumbnail_size
      .min(local_site.image_max_upload_size);
    if size <= 0 || size > max_dimension {
      return Err(LemmyErrorType::InvalidBodyField.into());
    }
  }
  Ok(())
}

fn image_cache_control(
  authenticated: bool,
  private_instance: bool,
  protected_resource: bool,
) -> &'static str {
  if authenticated || private_instance || protected_resource {
    "private, no-store"
  } else {
    "public, max-age=60"
  }
}

fn is_allowed_image_response_header(name: &str) -> bool {
  ALLOWED_IMAGE_RESPONSE_HEADERS.contains(&name)
}

#[derive(EnumString, Display, PartialEq, Debug, Default)]
#[strum(ascii_case_insensitive, serialize_all = "snake_case")]
enum PictrsFileType {
  Apng,
  Avif,
  Gif,
  #[default]
  Jpg,
  Jxl,
  Png,
  Webp,
}

fn set_content_disposition(client_res: &mut HttpResponseBuilder, filename: &str) {
  let encoded = urlencoding::encode(filename);
  let header_value = format!("inline; filename=\"{}\"", encoded);
  client_res.insert_header((CONTENT_DISPOSITION, header_value));
}

/// If the given URL is itself a Lemmy image proxy URL, recursively extract the
/// original image URL from its `url` query param. This handles federated posts
/// where the thumbnail URL from the origin instance is already a proxy URL that
/// gets re-proxied by the receiving instance.
fn is_proxy_url(path: &str) -> bool {
  path.ends_with("/api/v4/image/proxy") || path.ends_with("/api/v3/image_proxy")
}

fn unwrap_proxy_url(url: &Url) -> Url {
  let mut current = url.clone();
  for _ in 0..MAX_PROXY_URL_UNWRAP_DEPTH {
    if !is_proxy_url(current.path()) {
      break;
    }
    let Some(inner) = current
      .query_pairs()
      .find(|(key, _)| key == "url")
      .map(|(_, value)| value)
      .and_then(|value| Url::parse(&value).ok())
    else {
      break;
    };
    current = inner;
  }
  current
}

/// Extracts the final path segment from a URL, percent-decodes it, and returns a
/// download filename.
///
/// If `output_file_type` is set, the extension is replaced with that type.
/// Otherwise the original extension is preserved, or `.jpg` is added when none exists.
fn download_filename_from_url_path(
  path: &str,
  output_file_type: Option<PictrsFileType>,
) -> Option<String> {
  let raw = path
    .rsplit('/')
    .next()?
    .split('?')
    .next()
    .filter(|s| !s.is_empty())?;
  let decoded = urlencoding::decode(raw).unwrap_or_else(|_| raw.into());
  let name = decoded.as_ref();

  let has_ext = name.rsplit_once('.').is_some_and(|(s, _)| !s.is_empty());
  let stem = name
    .rsplit_once('.')
    .filter(|(s, _)| !s.is_empty())
    .map_or(name, |(s, _)| s);
  match output_file_type {
    None if has_ext => Some(name.into()),
    None => Some(format!("{name}.jpg")),
    Some(ft) => Some(format!("{stem}.{ft}")),
  }
}

/// Take file type from param, name, or use jpg if nothing is given
fn file_type(file_type: Option<String>, name: &str) -> LemmyResult<PictrsFileType> {
  let type_str = file_type
    .clone()
    .unwrap_or_else(|| name.split('.').next_back().unwrap_or("jpg").to_string());

  PictrsFileType::from_str(&type_str).with_lemmy_type(LemmyErrorType::NotAnImageType)
}

#[cfg(test)]
mod tests {
  use super::{
    MAX_PROXY_URL_UNWRAP_DEPTH, PictrsFileType, download_filename_from_url_path, get_image,
    image_cache_control, is_allowed_image_response_header, is_auth_required,
    set_content_disposition, unwrap_proxy_url, validate_image_max_size,
  };
  use crate::images::download::file_type;
  use actix_web::{
    HttpResponse,
    http::{StatusCode, header::CONTENT_DISPOSITION},
    test::TestRequest,
    web::{Path, Query},
  };
  use lemmy_api_utils::context::LemmyContext;
  use lemmy_db_schema::{
    impls::media::UploadRegistration,
    source::{
      community::{Community, CommunityInsertForm},
      local_site::LocalSite,
      media::{MediaObject, MediaObjectInsertForm, MediaReference},
      post::{Post, PostInsertForm},
      protected_media_reference::{ProtectedMediaReference, ProtectedMediaReferenceInsertForm},
    },
    test_data::TestData,
  };
  use lemmy_db_schema_file::enums::CommunityVisibility;
  use lemmy_db_views_local_image::api::ImageGetParams;
  use lemmy_diesel_utils::traits::Crud;
  use lemmy_utils::error::{LemmyErrorType, LemmyResult};
  use serial_test::serial;
  use url::Url;

  #[test]
  fn private_federated_site_requires_image_auth() {
    let private_federated = LocalSite {
      private_instance: true,
      federation_enabled: true,
      ..Default::default()
    };
    assert!(is_auth_required(None, &private_federated));
    assert!(!is_auth_required(None, &LocalSite::default()));
  }

  #[test]
  fn image_cache_control_protects_private_contexts() {
    assert_eq!(
      image_cache_control(false, false, false),
      "public, max-age=60"
    );
    assert_eq!(image_cache_control(true, false, false), "private, no-store");
    assert_eq!(image_cache_control(false, true, false), "private, no-store");
    assert_eq!(image_cache_control(false, false, true), "private, no-store");
  }

  #[test]
  fn image_response_headers_are_allowlisted() {
    for name in [
      "content-type",
      "content-length",
      "content-range",
      "accept-ranges",
      "etag",
      "last-modified",
    ] {
      assert!(is_allowed_image_response_header(name));
    }
    for name in ["set-cookie", "cache-control", "connection", "location"] {
      assert!(!is_allowed_image_response_header(name));
    }
  }

  #[test]
  fn proxy_image_size_is_bounded() {
    let site = LocalSite {
      image_max_thumbnail_size: 512,
      image_max_upload_size: 1024,
      ..Default::default()
    };
    assert!(validate_image_max_size(None, &site).is_ok());
    assert!(validate_image_max_size(Some(512), &site).is_ok());
    assert!(validate_image_max_size(Some(0), &site).is_err());
    assert!(validate_image_max_size(Some(-1), &site).is_err());
    assert!(validate_image_max_size(Some(513), &site).is_err());
  }

  #[test]
  fn proxy_url_unwrap_is_bounded() {
    let final_url = Url::parse("https://image.example/final.png").unwrap();
    let mut nested = final_url.clone();
    for _ in 0..(MAX_PROXY_URL_UNWRAP_DEPTH + 1) {
      nested = Url::parse(&format!(
        "https://proxy.example/api/v4/image/proxy?url={}",
        urlencoding::encode(nested.as_str())
      ))
      .unwrap();
    }
    assert_ne!(unwrap_proxy_url(&nested), final_url);
  }

  #[tokio::test]
  async fn image_file_type_tests() -> LemmyResult<()> {
    // Make sure files type outputs are getting lower-cased
    assert_eq!(PictrsFileType::Jpg.to_string(), "jpg".to_string());

    let file_url = "a8a7f07f-3ef2-40fa-849c-ae952f68f3ec.jpg";

    // Make sure wrong-cased file type requests are okay
    assert_eq!(
      PictrsFileType::Jpg,
      file_type(Some("JPg".to_string()), file_url)?
    );

    // Make sure converts are working
    assert_eq!(
      PictrsFileType::Avif,
      file_type(Some("AVif".to_string()), file_url)?
    );

    // Make sure wrong file type requests are okay with unwrap_or_default
    assert_eq!(
      PictrsFileType::Jpg,
      file_type(Some("jpeg".to_string()), file_url).unwrap_or_default()
    );
    assert_eq!(
      PictrsFileType::Jpg,
      file_type(Some("nonsense".to_string()), file_url).unwrap_or_default()
    );

    // Make sure missing file type requests are okay
    assert_eq!(PictrsFileType::Jpg, file_type(None, file_url)?);

    // jpeg
    let file_url = "a8a7f07f-3ef2-40fa-849c-ae952f68f3ec.jpeg";

    // Make sure jpeg one is okay
    assert_eq!(
      PictrsFileType::Jpg,
      file_type(None, file_url).unwrap_or_default()
    );

    // Make sure proxy ones are okay
    let proxy_url = "https://test.tld/pictrs/image/6d3b2f3f-7b29-4d9a-868e-b269423f4d6c.WEbP";
    assert_eq!(PictrsFileType::Webp, file_type(None, proxy_url)?);

    Ok(())
  }

  #[test]
  fn test_download_filename_from_url_path() {
    assert_eq!(
      download_filename_from_url_path("/images/photo.png", Some(PictrsFileType::Avif)),
      Some("photo.avif".to_string())
    );

    assert_eq!(
      download_filename_from_url_path("/images/archive", Some(PictrsFileType::Webp)),
      Some("archive.webp".to_string())
    );

    assert_eq!(
      download_filename_from_url_path("/images/photo.tar.gz", Some(PictrsFileType::Jpg)),
      Some("photo.tar.jpg".to_string())
    );

    assert_eq!(
      download_filename_from_url_path("/images/%C3%A9l%C3%A9phant.png", Some(PictrsFileType::Jxl)),
      Some("éléphant.jxl".to_string())
    );

    // Without output file type, original extension is preserved
    assert_eq!(
      download_filename_from_url_path("/images/photo.png", None),
      Some("photo.png".to_string())
    );

    // Without output file type and no extension, falls back to .jpg
    assert_eq!(
      download_filename_from_url_path("/images/noextension", None),
      Some("noextension.jpg".to_string())
    );
  }

  #[test]
  fn test_set_content_disposition() {
    let mut builder = HttpResponse::build(StatusCode::OK);

    // ASCII filename: URL-encoded, preserving characters allowed by urlencoding::encode
    set_content_disposition(&mut builder, "photo.jpg");
    let res = builder.finish();
    assert_eq!(
      res
        .headers()
        .get(CONTENT_DISPOSITION)
        .and_then(|header| header.to_str().ok()),
      Some("inline; filename=\"photo.jpg\"")
    );

    // Spaces are encoded
    let mut builder2 = HttpResponse::build(StatusCode::OK);
    set_content_disposition(&mut builder2, "my photo.jpg");
    let res2 = builder2.finish();
    assert_eq!(
      res2
        .headers()
        .get(CONTENT_DISPOSITION)
        .and_then(|header| header.to_str().ok()),
      Some("inline; filename=\"my%20photo.jpg\"")
    );

    // Non-ASCII characters are UTF-8 percent-encoded
    let mut builder3 = HttpResponse::build(StatusCode::OK);
    set_content_disposition(&mut builder3, "héron.jpg");
    let res3 = builder3.finish();
    assert_eq!(
      res3
        .headers()
        .get(CONTENT_DISPOSITION)
        .and_then(|header| header.to_str().ok()),
      Some("inline; filename=\"h%C3%A9ron.jpg\"")
    );
  }

  #[tokio::test]
  #[serial]
  async fn unregistered_alias_is_not_forwarded_to_pictrs() -> LemmyResult<()> {
    let base = LemmyContext::init_test_context().await;
    let data = TestData::create(&mut base.pool()).await?;
    let context = LemmyContext::with_test_tenant(&base, data.local_site.id).await?;
    let tenant = context
      .tenant()
      .expect("tenant context")
      .as_ref()
      .clone();
    let web_context = actix_web::web::Data::new(context.app_data().clone());
    let alias = format!(
      "missing-{}",
      chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
    );
    let err = get_image(
      Path::from(alias),
      Query(ImageGetParams::default()),
      TestRequest::default().to_http_request(),
      None,
      web_context,
      tenant,
    )
    .await
    .err()
    .expect("unregistered alias must fail");
    assert_eq!(LemmyErrorType::NotFound, err.error_type);
    data.delete(&mut context.pool()).await
  }

  #[tokio::test]
  #[serial]
  async fn deleted_media_row_is_not_forwarded_to_pictrs() -> LemmyResult<()> {
    let base = LemmyContext::init_test_context().await;
    let data = TestData::create(&mut base.pool()).await?;
    let context = LemmyContext::with_test_tenant(&base, data.local_site.id).await?;
    let tenant = context.tenant().expect("tenant context").as_ref().clone();
    let web_context = actix_web::web::Data::new(context.app_data().clone());
    let suffix = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let alias = format!("deleted-{suffix}");
    let (media, _) = MediaObject::create_or_read(
      &mut context.pool(),
      &MediaObjectInsertForm {
        content_hash: format!("deleted-hash-{suffix}"),
        canonical_pictrs_alias: alias.clone(),
        size_bytes: 10,
        width: 1,
        height: 1,
        content_type: "image/png".into(),
        blurhash: None,
      },
    )
    .await?;
    assert_eq!(1, MediaObject::delete_by_alias(&mut context.pool(), &alias).await?);
    assert!(MediaObject::read(&mut context.pool(), media.id).await?.is_none());
    let err = get_image(
      Path::from(alias),
      Query(ImageGetParams::default()),
      TestRequest::default().to_http_request(),
      None,
      web_context,
      tenant,
    )
    .await
    .err()
    .expect("deleted media row must fail");
    assert_eq!(LemmyErrorType::NotFound, err.error_type);
    data.delete(&mut context.pool()).await
  }

  #[tokio::test]
  #[serial]
  async fn protected_image_keeps_access_checks() -> LemmyResult<()> {
    let base = LemmyContext::init_test_context().await;
    let pool = &mut base.pool();
    let data = TestData::create(pool).await?;
    let community = Community::create(
      pool,
      &CommunityInsertForm {
        local: Some(true),
        origin_local_site_id: Some(data.local_site.id),
        visibility: Some(CommunityVisibility::Private),
        ..CommunityInsertForm::new(data.instance.id, "protected_media".into(), "key".into())
      },
    )
    .await?;
    let post = Post::create(
      pool,
      &PostInsertForm {
        origin_local_site_id: Some(data.local_site.id),
        ..PostInsertForm::new("protected media post".into(), data.person.id, community.id)
      },
    )
    .await?;
    let suffix = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let alias = format!("protected-{suffix}");
    let registration = MediaReference::register_upload(
      pool,
      &MediaObjectInsertForm {
        content_hash: format!("protected-hash-{suffix}"),
        canonical_pictrs_alias: alias.clone(),
        size_bytes: 10,
        width: 1,
        height: 1,
        content_type: "image/png".into(),
        blurhash: None,
      },
      data.local_site.id,
      None,
      Some(post.id),
      "protected",
    )
    .await?;
    let media = match registration {
      UploadRegistration::Ready(media, _) => media,
      UploadRegistration::Retry(_) => {
        return Err(lemmy_utils::error::LemmyErrorType::CouldntCreate.into());
      }
    };
    let reference = MediaReference::list_for_site_and_media(pool, data.local_site.id, media.id)
      .await?
      .into_iter()
      .next()
      .ok_or(lemmy_utils::error::LemmyErrorType::NotFound)?;
    ProtectedMediaReference::ensure(
      pool,
      &ProtectedMediaReferenceInsertForm {
        local_site_id: data.local_site.id,
        file_reference_id: None,
        media_reference_id: Some(reference.id),
        post_id: Some(post.id),
        private_message_id: None,
      },
    )
    .await?;

    let context = LemmyContext::with_test_tenant(&base, data.local_site.id).await?;
    let tenant = context.tenant().expect("tenant context").as_ref().clone();
    let web_context = actix_web::web::Data::new(context.app_data().clone());
    let err = get_image(
      Path::from(alias),
      Query(ImageGetParams::default()),
      TestRequest::default().to_http_request(),
      None,
      web_context,
      tenant,
    )
    .await
    .err()
    .expect("anonymous protected read must fail");
    assert_eq!(LemmyErrorType::NotFound, err.error_type);
    data.delete(&mut context.pool()).await
  }
}
