use crate::{
  context::LemmyContext,
  send_activity::{ActivityChannel, SendActivityData},
};
use activitypub_federation::{config::Data, resolver::ValidatingDnsResolver};
use chrono::{DateTime, Utc};
use encoding_rs::{Encoding, UTF_8};
use futures::StreamExt;
use lemmy_db_schema::{
  impls::media::UploadRegistration,
  source::{
    images::{ImageDetails, ImageDetailsInsertForm},
    local_site::LocalSite,
    media::{MediaDeletionQueueRow, MediaObject, MediaObjectInsertForm, MediaReference},
    post::{Post, PostUpdateForm},
    post_thumbnail::{PostThumbnailSource, PostThumbnailSourceForm},
  },
};
use lemmy_db_schema_file::{
  PersonId,
  enums::ImageMode,
  newtypes::{LocalSiteId, PostId},
  schema::{media_deletion_queue, media_object, media_reference},
};
use lemmy_db_views_post::api::{LinkMetadata, OpenGraphData};
use lemmy_db_views_site::SiteView;
use lemmy_diesel_utils::{connection::get_conn, traits::Crud};
use lemmy_utils::{
  REQWEST_TIMEOUT, VERSION,
  error::{LemmyError, LemmyErrorExt, LemmyErrorType, LemmyResult, UntranslatedError},
  settings::structs::Settings,
};
use mime::{Mime, TEXT_HTML};
use reqwest::{
  Client, ClientBuilder, Response, StatusCode,
  dns::{Addrs, Name, Resolve, Resolving},
  header::{CONTENT_TYPE, LOCATION, RANGE},
  redirect::Policy,
};
use reqwest_middleware::ClientWithMiddleware;
use serde::{Deserialize, Serialize};
use std::{
  net::{IpAddr, SocketAddr},
  sync::Arc,
  time::Duration,
};
use tokio::net::lookup_host;
use tracing::{info, warn};
use url::Url;
use urlencoding::encode;
use webpage::{HTML, OpengraphObject};

pub fn client_builder(settings: &Settings) -> ClientBuilder {
  // https://github.com/seanmonstar/reqwest/issues/2924
  let _ = rustls::crypto::ring::default_provider().install_default();

  let user_agent = format!(
    "LemmyMS/{}; +{}",
    *VERSION,
    settings.get_protocol_and_hostname()
  );

  // Validate resolved IPs on every connection to prevent SSRF and DNS rebinding attacks.
  // Allow local requests to pictrs and the local domain, including on the actual ports.
  let mut allow_hosts = vec![];
  if let Ok(url) = settings.get_protocol_and_hostname().parse::<Url>() {
    allow_hosts.push(url);
  }
  if let Ok(pictrs) = settings.pictrs() {
    allow_hosts.push(pictrs.url);
  }

  Client::builder()
    .user_agent(user_agent.clone())
    .timeout(REQWEST_TIMEOUT)
    .connect_timeout(REQWEST_TIMEOUT)
    .redirect(Policy::none())
    .dns_resolver(ValidatingDnsResolver::new(
      allow_hosts,
      !cfg!(debug_assertions),
    ))
}

/// Reject addresses which can reach internal services or are otherwise not globally routable.
fn is_public_ip(ip: IpAddr) -> bool {
  match ip.to_canonical() {
    IpAddr::V4(ip) => {
      let octets = ip.octets();
      !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || octets[0] == 0
        || (octets[0] == 100 && (octets[1] & 0xc0) == 0x40)
        || (octets[0] == 198 && (octets[1] & 0xfe) == 0x12)
        || octets[0] >= 240)
    }
    IpAddr::V6(ip) => {
      let segments = ip.segments();
      let not_global_unicast = segments[0] & 0xe000 != 0x2000;
      let non_public_prefix = matches!(
        segments,
        [0x2001, 0x0000, ..]
          | [0x2001, 0x0002, 0x0000, ..]
          | [0x2001, 0x0db8, ..]
          | [0x2002, ..]
          | [0x3fff, 0..=0x0fff, ..]
      );
      !(not_global_unicast
        || non_public_prefix
        || ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_unique_local()
        || ip.is_unicast_link_local()
        || ip.is_multicast())
    }
  }
}

fn is_local_hostname(host: &str) -> bool {
  let host = host.trim_end_matches('.').to_ascii_lowercase();
  host.is_empty()
    || host == "localhost"
    || host.ends_with(".localhost")
    || host.ends_with(".local")
    || host.ends_with(".internal")
    || host.ends_with(".home.arpa")
}

fn validate_public_url_shape(url: &Url) -> LemmyResult<()> {
  if !matches!(url.scheme(), "http" | "https")
    || !url.username().is_empty()
    || url.password().is_some()
    || url.fragment().is_some()
  {
    return Err(LemmyErrorType::InvalidUrl.into());
  }

  let expected_port = if url.scheme() == "https" { 443 } else { 80 };
  if let Some(port) = url.port()
    && port != expected_port
  {
    return Err(LemmyErrorType::InvalidUrl.into());
  }

  match url.host() {
    Some(url::Host::Domain(domain)) if is_local_hostname(domain) => {
      Err(LemmyErrorType::InvalidUrl.into())
    }
    Some(url::Host::Ipv4(ip)) if !is_public_ip(ip.into()) => {
      Err(LemmyErrorType::InvalidIpAddress.into())
    }
    Some(url::Host::Ipv6(ip)) if !is_public_ip(ip.into()) => {
      Err(LemmyErrorType::InvalidIpAddress.into())
    }
    Some(_) => Ok(()),
    None => Err(LemmyErrorType::InvalidUrl.into()),
  }
}

async fn resolve_public_host(host: &str, port: Option<u16>) -> Result<Vec<SocketAddr>, String> {
  let host = host.trim_end_matches('.').to_ascii_lowercase();
  if let Ok(ip) = host.parse::<IpAddr>() {
    if !is_public_ip(ip) {
      return Err(format!("non-public IP address {ip}"));
    }
    return Ok(vec![SocketAddr::new(ip, port.unwrap_or(0))]);
  }

  let addrs = lookup_host((host.as_str(), port.unwrap_or(0)))
    .await
    .map_err(|e| e.to_string())?
    .collect::<Vec<_>>();
  if addrs.is_empty() || addrs.iter().any(|addr| !is_public_ip(addr.ip())) {
    return Err(format!("host {host} does not resolve exclusively to public IPs"));
  }
  Ok(addrs)
}

#[derive(Clone, Copy, Debug)]
struct PublicOnlyDnsResolver;

impl Resolve for PublicOnlyDnsResolver {
  fn resolve(&self, name: Name) -> Resolving {
    let host = name.as_str().trim_end_matches('.').to_owned();
    Box::pin(async move {
      let addrs = resolve_public_host(&host, None).await.map_err(|error| {
        Box::new(std::io::Error::other(error)) as Box<dyn std::error::Error + Send + Sync>
      })?;
      Ok(Box::new(addrs.into_iter()) as Addrs)
    })
  }
}

/// Build a client for endpoints controlled by site admins. Unlike the federation client this
/// client never allowlists local hosts or skips validation in debug builds, disables proxies and
/// redirects, and validates every DNS result again at connection time.
pub fn public_client_builder(settings: &Settings) -> ClientBuilder {
  let _ = rustls::crypto::ring::default_provider().install_default();
  let user_agent = format!(
    "LemmyMS/{}; +{}",
    *VERSION,
    settings.get_protocol_and_hostname()
  );

  Client::builder()
    .user_agent(user_agent)
    .timeout(REQWEST_TIMEOUT)
    .connect_timeout(REQWEST_TIMEOUT)
    .redirect(Policy::none())
    .no_proxy()
    .dns_resolver(Arc::new(PublicOnlyDnsResolver))
}

/// Validate the syntactic parts of a user-supplied OAuth endpoint without doing network I/O.
pub fn validate_public_url_syntax(url: &Url) -> LemmyResult<()> {
  validate_public_url_shape(url)
}

/// Validate an OAuth endpoint before connecting. Resolution and connection-time DNS validation
/// both reject mixed public/private DNS answers and DNS rebinding.
pub async fn validate_public_url(url: &Url) -> LemmyResult<()> {
  validate_public_url_shape(url)?;
  let Some(host) = url.host_str() else {
    return Err(LemmyErrorType::InvalidUrl.into());
  };
  let port = url.port_or_known_default();
  let resolved = tokio::time::timeout(
    Duration::from_secs(5),
    resolve_public_host(host, port),
  )
  .await
  .map_err(|_| LemmyErrorType::InvalidUrl)?
  .map_err(|_| LemmyErrorType::InvalidIpAddress)?;
  if resolved.is_empty() {
    return Err(LemmyErrorType::InvalidIpAddress.into());
  }
  Ok(())
}

#[cfg(test)]
#[expect(clippy::expect_used, clippy::unwrap_used)]
mod public_url_tests {
  use super::{
    append_chunk_within_budget, is_public_ip, redirect_target, url_for_log, validate_public_url,
    validate_public_url_syntax,
  };
  use lemmy_utils::error::LemmyErrorType;
  use reqwest::StatusCode;
  use url::Url;

  #[test]
  fn rejects_non_public_literal_ips() {
    for address in [
      "127.0.0.1",
      "10.0.0.1",
      "169.254.1.1",
      "100.64.0.1",
      "192.0.2.1",
      "::1",
      "fc00::1",
      "fe80::1",
      "::ffff:127.0.0.1",
      "64:ff9b::10.0.0.1",
    ] {
      assert!(
        !is_public_ip(address.parse().expect("ip")),
        "{address} must not be public"
      );
    }
    assert!(is_public_ip("8.8.8.8".parse().expect("ip")));
    assert!(is_public_ip("2606:4700:4700::1111".parse().expect("ip")));
  }

  #[test]
  fn validates_oauth_url_shape() {
    assert!(validate_public_url_syntax(&Url::parse("https://identity.example/token").unwrap()).is_ok());
    for value in [
      "ftp://identity.example/token",
      "https://user:pass@identity.example/token",
      "https://identity.example:8443/token",
      "http://localhost/token",
      "http://127.0.0.1/token",
      "http://[::ffff:127.0.0.1]/token",
    ] {
      assert!(
        validate_public_url_syntax(&Url::parse(value).unwrap()).is_err(),
        "{value} must be rejected"
      );
    }
  }

  #[actix_web::test]
  async fn rejects_local_dns_resolution() {
    let url = Url::parse("http://localhost/token").unwrap();
    assert_eq!(
      validate_public_url(&url).await.unwrap_err().error_type,
      LemmyErrorType::InvalidUrl
    );
  }

  #[test]
  fn metadata_redirect_requires_one_safe_hop() {
    let base = Url::parse("https://example.com/posts/1").unwrap();
    assert_eq!(
      redirect_target(&base, StatusCode::OK, Some("/next"), false).unwrap(),
      None
    );
    assert_eq!(
      redirect_target(&base, StatusCode::FOUND, Some("/next"), false).unwrap(),
      Some(Url::parse("https://example.com/next").unwrap())
    );
    assert!(
      redirect_target(
        &base,
        StatusCode::FOUND,
        Some("https://other.example/"),
        true
      )
      .is_err()
    );
    assert!(redirect_target(&base, StatusCode::FOUND, None, false).is_err());
    assert_eq!(
      redirect_target(
        &base,
        StatusCode::NOT_MODIFIED,
        Some("/next"),
        false
      )
      .unwrap(),
      None
    );
  }

  #[test]
  fn metadata_buffer_stops_at_budget() {
    let mut bytes = vec![0_u8; 3];
    assert!(append_chunk_within_budget(&mut bytes, &[4, 5, 6, 7], 5));
    assert_eq!(bytes, vec![0, 0, 0, 4, 5]);
    assert!(append_chunk_within_budget(&mut bytes, &[8], 5));
    assert_eq!(bytes, vec![0, 0, 0, 4, 5]);
  }

  #[test]
  fn metadata_log_url_omits_credentials_and_query() {
    let url = Url::parse("https://user:secret@example.com/path?token=abc#frag").unwrap();
    assert_eq!(url_for_log(&url).as_str(), "https://example.com/path");
  }
}

/// Fetches metadata for the given link and optionally generates thumbnail.
pub async fn fetch_link_metadata(
  url: &Url,
  context: &Data<LemmyContext>,
  recursion: bool,
) -> LemmyResult<LinkMetadata> {
  if url.scheme() != "http" && url.scheme() != "https" {
    return Err(LemmyErrorType::InvalidUrl.into());
  }
  context.is_valid_ip(url).await?;

  info!("Fetching site metadata for url: {}", url_for_log(url));
  // We only fetch the first MB of data in order to not waste bandwidth especially for large
  // binary files. This high limit is particularly needed for youtube, which includes a lot of
  // javascript code before the opengraph tags. Mastodon also uses a 1 MB limit:
  // https://github.com/mastodon/mastodon/blob/295ad6f19a016b3f16e1201ffcbb1b3ad6b455a2/app/lib/request.rb#L213
  let bytes_to_fetch = 1024 * 1024;
  let response = context
    .client()
    .get(url.as_str())
    // we only need the first chunk of data. Note that we do not check for Accept-Range so the
    // server may ignore this and still respond with the full response
    .header(RANGE, format!("bytes=0-{}", bytes_to_fetch - 1)) /* -1 because inclusive */
    .send()
    .await?;

  // Manually follow one redirect, using internal IP check. Further redirects are ignored.
  let location = response
    .headers()
    .get(LOCATION)
    .and_then(|l| l.to_str().ok());
  if let Some(next_url) = redirect_target(url, response.status(), location, recursion)? {
    return Box::pin(fetch_link_metadata(&next_url, context, true)).await;
  }
  let response = response.error_for_status()?;

  let mut content_type: Option<Mime> = response
    .headers()
    .get(CONTENT_TYPE)
    .and_then(|h| h.to_str().ok())
    .and_then(|h| h.parse().ok())
    // If we don't get a content_type from the response (e.g. if the server is down),
    // then try to infer the content_type from the file extension.
    .or(mime_guess::from_path(url.path()).first());

  let opengraph_data = {
    let is_html = content_type
      .as_ref()
      .map(|c| {
        // application/xhtml+xml is a subset of HTML
        let application_xhtml: Mime = "application/xhtml+xml".parse::<Mime>().unwrap_or(TEXT_HTML);
        let allowed_mime_types = [TEXT_HTML.essence_str(), application_xhtml.essence_str()];
        allowed_mime_types.contains(&c.essence_str())
      })
      .unwrap_or_default();

    if is_html {
      // Can't use .text() here, because it only checks the content header, not the actual bytes
      // https://github.com/misaka4e21/LemmyMultisite/issues/1964
      // So we want to do deep inspection of the actually returned bytes but need to be careful
      // not spend too much time parsing binary data as HTML
      // only take first bytes regardless of how many bytes the server returns
      let html_bytes = collect_bytes_until_limit(response, bytes_to_fetch).await?;
      extract_opengraph_data(&html_bytes, url)
        .map_err(|e| info!("{e}"))
        .unwrap_or_default()
    } else {
      let is_octet_type = content_type
        .as_ref()
        .map(|c| c.subtype() == "octet-stream")
        .unwrap_or_default();

      // Overwrite the content type if its an octet type
      if is_octet_type {
        // Don't need to fetch as much data for this as we do with opengraph
        let octet_bytes = collect_bytes_until_limit(response, 512).await?;
        content_type =
          infer::get(&octet_bytes).map_or(content_type, |t| t.mime_type().parse().ok());
      }

      Default::default()
    }
  };

  Ok(LinkMetadata {
    opengraph_data,
    content_type: content_type.map(|c| c.to_string()),
  })
}

async fn collect_bytes_until_limit(
  response: Response,
  requested_bytes: usize,
) -> Result<Vec<u8>, LemmyError> {
  let mut stream = response.bytes_stream();
  let mut bytes = Vec::with_capacity(requested_bytes);
  while let Some(chunk) = stream.next().await {
    let chunk = chunk.map_err(LemmyError::from)?;
    if append_chunk_within_budget(&mut bytes, &chunk, requested_bytes) {
      break;
    }
  }
  Ok(bytes)
}

fn append_chunk_within_budget(bytes: &mut Vec<u8>, chunk: &[u8], limit: usize) -> bool {
  let remaining = limit.saturating_sub(bytes.len());
  bytes.extend(chunk.iter().copied().take(remaining));
  bytes.len() >= limit
}

fn redirect_target(
  url: &Url,
  status: StatusCode,
  location: Option<&str>,
  recursion: bool,
) -> LemmyResult<Option<Url>> {
  if !matches!(
    status,
    StatusCode::MOVED_PERMANENTLY
      | StatusCode::FOUND
      | StatusCode::SEE_OTHER
      | StatusCode::TEMPORARY_REDIRECT
      | StatusCode::PERMANENT_REDIRECT
  ) {
    return Ok(None);
  }
  if recursion {
    return Err(LemmyErrorType::InvalidUrl.into());
  }
  let location = location.ok_or(LemmyErrorType::InvalidUrl)?;
  let next_url = url
    .join(location)
    .map_err(|_| LemmyErrorType::InvalidUrl)?;
  Ok(Some(next_url))
}

fn url_for_log(url: &Url) -> Url {
  let mut sanitized = url.clone();
  let _ = sanitized.set_username("");
  let _ = sanitized.set_password(None);
  sanitized.set_query(None);
  sanitized.set_fragment(None);
  sanitized
}

/// Generates and saves a post thumbnail and metadata.
///
/// Takes a callback to generate a send activity task, so that post can be federated with metadata.
///
/// TODO: `federated_thumbnail` param can be removed once we federate full metadata and can
///       write it to db directly, without calling this function.
///       https://github.com/misaka4e21/LemmyMultisite/issues/4598
pub async fn generate_post_link_metadata(
  post: Post,
  custom_thumbnail: Option<Url>,
  send_activity: impl FnOnce(Post) -> Option<SendActivityData> + Send + 'static,
  context: Data<LemmyContext>,
) -> LemmyResult<()> {
  let metadata = match &post.url {
    Some(url) => fetch_link_metadata(url, &context, false)
      .await
      .unwrap_or_default(),
    _ => Default::default(),
  };

  let is_image_post = metadata
    .content_type
    .as_ref()
    .is_some_and(|content_type| content_type.starts_with("image"));

  // Decide if we are allowed to generate local thumbnail
  let SiteView {
    site, local_site, ..
  } = match context.tenant() {
    Some(tenant) => tenant.site_view.clone(),
    None => SiteView::read_by_hostname(&mut context.pool(), context.hostname()).await?,
  };
  let allow_sensitive = site.content_warning.is_some();
  let allow_generate_thumbnail = allow_sensitive || !post.nsfw;

  let image_url = if is_image_post {
    post.url.clone()
  } else {
    metadata.opengraph_data.image.clone()
  };
  let thumbnail_source_hash = custom_thumbnail
    .as_ref()
    .map(ToString::to_string)
    .or_else(|| image_url.as_ref().map(ToString::to_string));

  // Canonical rows keep the source URL. Views build the per-site proxy or pict-rs URL.
  let thumbnail_alias = if custom_thumbnail.is_none()
    && allow_generate_thumbnail
    && let Some(url) = image_url.clone()
  {
    generate_pictrs_thumbnail(&post, &url, &local_site, &context)
      .await
      .map_err(|e| warn!("Failed to generate thumbnail: {e}"))
      .ok()
      .flatten()
  } else {
    None
  };

  let form = PostUpdateForm {
    url: None,
    embed_title: Some(metadata.opengraph_data.title),
    embed_description: Some(metadata.opengraph_data.description),
    embed_video_url: Some(metadata.opengraph_data.embed_video_url),
    embed_video_width: Some(metadata.opengraph_data.video_width.map(i32::from)),
    embed_video_height: Some(metadata.opengraph_data.video_height.map(i32::from)),
    thumbnail_url: Some(match &thumbnail_source_hash {
      Some(source) => Some(Url::parse(source)?.into()),
      None => None,
    }),
    url_content_type: Some(metadata.content_type),
    ..Default::default()
  };
  let updated_post = Post::update(&mut context.pool(), post.id, &form).await?;
  if let Some(source_hash) = thumbnail_source_hash {
    PostThumbnailSource::upsert(
      &mut context.pool(),
      &PostThumbnailSourceForm {
        post_id: updated_post.id,
        source_hash,
        pictrs_alias: thumbnail_alias,
      },
    )
    .await?;
  }
  if let Some(send_activity) = send_activity(updated_post) {
    ActivityChannel::submit_activity(send_activity, &context)?;
  }
  Ok(())
}

/// Extract site metadata from HTML Opengraph attributes.
fn extract_opengraph_data(html_bytes: &[u8], url: &Url) -> LemmyResult<OpenGraphData> {
  let html = String::from_utf8_lossy(html_bytes);

  let mut page = HTML::from_string(html.to_string(), None)?;

  // If the web page specifies that it isn't actually UTF-8, re-decode the received bytes with the
  // proper encoding. If the specified encoding cannot be found, fall back to the original UTF-8
  // version.
  if let Some(charset) = page.meta.get("charset")
    && charset != UTF_8.name()
    && let Some(encoding) = Encoding::for_label(charset.as_bytes())
  {
    page = HTML::from_string(encoding.decode(html_bytes).0.into(), None)?;
  }

  let page_title = page.title;
  let page_description = page.description;

  let og_description = page
    .opengraph
    .properties
    .get("description")
    .map(std::string::ToString::to_string);
  let og_title = page
    .opengraph
    .properties
    .get("title")
    .map(std::string::ToString::to_string);
  let og_image = page
    .opengraph
    .images
    .first()
    .filter(|v| !v.url.is_empty())
    // join also works if the target URL is absolute
    .and_then(|ogo| url.join(&ogo.url).ok());

  let (og_image_width, og_image_height) =
    extract_opengraph_width_and_height(page.opengraph.images.first());

  let og_embed_url = page
    .opengraph
    .videos
    .first()
    // Sometime sites provide `og:video` tags with empty content
    .filter(|v| !v.url.is_empty())
    // join also works if the target URL is absolute
    .and_then(|v| url.join(&v.url).ok());

  let (og_video_width, og_video_height) =
    extract_opengraph_width_and_height(page.opengraph.videos.first());

  Ok(OpenGraphData {
    title: og_title.or(page_title),
    description: og_description.or(page_description),
    image: og_image.map(Into::into),
    image_width: og_image_width,
    image_height: og_image_height,
    embed_video_url: og_embed_url.map(Into::into),
    video_width: og_video_width,
    video_height: og_video_height,
  })
}

fn extract_opengraph_width_and_height(ogo: Option<&OpengraphObject>) -> (Option<u16>, Option<u16>) {
  (
    ogo.and_then(|ogo| extract_opengraph_int_field(ogo, "width")),
    ogo.and_then(|ogo| extract_opengraph_int_field(ogo, "height")),
  )
}

fn extract_opengraph_int_field(ogo: &OpengraphObject, field: &str) -> Option<u16> {
  let w = ogo.properties.get(field)?;
  w.parse::<u16>().ok()
}

#[derive(Deserialize, Serialize, Debug)]
pub struct PictrsResponse {
  #[serde(default)]
  pub files: Vec<PictrsFile>,
  pub msg: String,
}

#[derive(Deserialize, Serialize, Debug)]
pub struct PictrsFile {
  pub file: String,
  pub details: PictrsFileDetails,
}

impl PictrsFile {
  pub fn image_url(&self, protocol_and_hostname: &str) -> Result<Url, url::ParseError> {
    Url::parse(&format!(
      "{protocol_and_hostname}/api/v4/image/{}",
      self.file
    ))
  }
}

/// Stores extra details about a Pictrs image.
#[derive(Deserialize, Serialize, Debug)]
pub struct PictrsFileDetails {
  /// In pixels
  pub width: u16,
  /// In pixels
  pub height: u16,
  pub content_type: String,
  pub created_at: DateTime<Utc>,
  pub blurhash: Option<String>,
}

impl PictrsFileDetails {
  /// Builds the image form. This should always use the thumbnail_url,
  /// Because the post_view joins to it
  pub fn build_image_details_form(
    &self,
    thumbnail_url: &Url,
    source_hash: Option<String>,
  ) -> ImageDetailsInsertForm {
    ImageDetailsInsertForm {
      link: thumbnail_url.clone().into(),
      source_hash,
      width: self.width.into(),
      height: self.height.into(),
      content_type: self.content_type.clone(),
      blurhash: self.blurhash.clone(),
    }
  }
}

/// Purges an image from pictrs
/// Note: This should often be coerced from a Result to .ok() in order to fail softly, because:
/// - It might fail due to image being not local
/// - It might not be an image
/// - Pictrs might not be set up
pub async fn purge_image_from_pictrs_url(
  image_url: &Url,
  context: &Data<LemmyContext>,
) -> LemmyResult<()> {
  context.is_valid_ip(image_url).await?;
  is_image_content_type(context.pictrs_client(), image_url).await?;

  let alias = image_url
    .path_segments()
    .ok_or(UntranslatedError::PurgeInvalidImageUrl)?
    .next_back()
    .ok_or(UntranslatedError::PurgeInvalidImageUrl)?;

  purge_image_from_pictrs(alias, context).await
}

pub async fn purge_image_from_pictrs(alias: &str, context: &LemmyContext) -> LemmyResult<()> {
  delete_queued_image_alias(alias, context).await
}

/// Deletes an alias for an image from the local db and pictrs. If it's not the last / only alias,
/// the image might remain.
///
/// # Security Warning
/// This is a low-level function that doesn't check if the user is allowed to delete the image
/// alias. Callers MUST check if the user has permission to delete the alias
/// before calling this function (the user is an admin or the image belongs to the user).
pub async fn delete_image_alias(alias: &str, context: &LemmyContext) -> LemmyResult<()> {
  delete_image_alias_inner(alias, context, false)
    .await
    .map(|_| ())
}

/// Deletes an alias which was queued after its last tracked reference disappeared.
pub async fn delete_queued_image_alias(alias: &str, context: &LemmyContext) -> LemmyResult<()> {
  delete_queued_image_alias_with_outcome(alias, context)
    .await
    .map(|_| ())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueuedMediaDeletionOutcome {
  Deleted,
  Released,
  Missing,
}

pub async fn delete_queued_image_alias_with_outcome(
  alias: &str,
  context: &LemmyContext,
) -> LemmyResult<QueuedMediaDeletionOutcome> {
  delete_image_alias_inner(alias, context, true).await
}

/// Registers an upload without reusing an alias that is being deleted.
pub async fn register_uploaded_media(
  form: &MediaObjectInsertForm,
  site_id: LocalSiteId,
  owner: Option<PersonId>,
  post_id: Option<PostId>,
  purpose: &str,
  context: &LemmyContext,
) -> LemmyResult<(MediaObject, bool)> {
  for _ in 0..8 {
    match MediaReference::register_upload(
      &mut context.pool(),
      form,
      site_id,
      owner,
      post_id,
      purpose,
    )
    .await?
    {
      UploadRegistration::Ready(media, created) => return Ok((media, created)),
      UploadRegistration::Retry(Some(alias)) => delete_queued_image_alias(&alias, context).await?,
      UploadRegistration::Retry(None) => tokio::task::yield_now().await,
    }
  }
  Err(LemmyErrorType::CouldntUpdate.into())
}

async fn delete_image_alias_inner(
  alias: &str,
  context: &LemmyContext,
  require_queue: bool,
) -> LemmyResult<QueuedMediaDeletionOutcome> {
  use diesel::{
    ExpressionMethods, OptionalExtension, QueryDsl,
    dsl::{delete, exists, select},
  };
  use diesel_async::{AsyncConnection, RunQueryDsl};
  #[derive(diesel::QueryableByName)]
  struct BoolValue {
    #[diesel(sql_type = diesel::sql_types::Bool)]
    value: bool,
  }
  let pictrs_config = context.settings().pictrs()?;
  let url = format!("{}internal/delete?alias={}", pictrs_config.url, alias);
  let mut pool = context.pool();
  let conn = &mut get_conn(&mut pool).await?;
  let (outcome, http_error) = conn
    .transaction::<(QueuedMediaDeletionOutcome, Option<String>), LemmyError, _>(async |conn| {
      let registered = media_object::table
        .filter(media_object::canonical_pictrs_alias.eq(alias))
        .for_update()
        .first::<MediaObject>(conn)
        .await
        .optional()?;
      if registered.is_none() && require_queue {
        return Ok((QueuedMediaDeletionOutcome::Missing, None));
      }
      if let Some(media) = &registered {
        let ready = diesel::sql_query(
          "SELECT completed AS value FROM media_reference_backfill_state WHERE singleton = true",
        )
        .get_result::<BoolValue>(conn)
        .await?;
        if !ready.value {
          let reason = "media reference backfill is not complete";
          let queued = media_deletion_queue::table
            .find(media.id)
            .first::<MediaDeletionQueueRow>(conn)
            .await
            .optional()?;
          if queued.is_some() {
            MediaDeletionQueueRow::record_attempt_in_conn(conn, media.id, Some(reason)).await?;
          }
          return Ok((
            QueuedMediaDeletionOutcome::Missing,
            Some(reason.to_string()),
          ));
        }
        if require_queue {
          let queued = media_deletion_queue::table
            .find(media.id)
            .first::<MediaDeletionQueueRow>(conn)
            .await
            .optional()?;
          if queued.is_none() {
            return Err(LemmyErrorType::CouldntUpdate.into());
          }
          let upload_refs = select(exists(
            media_reference::table.filter(media_reference::media_id.eq(media.id)),
          ))
          .get_result::<bool>(conn)
          .await?;
          let content_refs = diesel::sql_query(
            "SELECT EXISTS(SELECT 1 FROM media_content_reference WHERE media_id = $1) AS value",
          )
          .bind::<diesel::sql_types::BigInt, _>(media.id)
          .get_result::<BoolValue>(conn)
          .await?
          .value;
          if upload_refs || content_refs {
            delete(media_deletion_queue::table.find(media.id))
              .execute(conn)
              .await?;
            return Ok((QueuedMediaDeletionOutcome::Released, None));
          }
        }
      }
      let send_result = context
        .pictrs_client()
        .post(&url)
        .header(
          "X-Api-Token",
          pictrs_config.api_key.clone().unwrap_or_default(),
        )
        .timeout(REQWEST_TIMEOUT)
        .send()
        .await
        .map_err(|e| e.to_string())
        .and_then(|response| {
          if response.status() == reqwest::StatusCode::NOT_FOUND {
            Ok(())
          } else {
            response
              .error_for_status()
              .map(|_| ())
              .map_err(|e| e.to_string())
          }
        });
      if let Err(error) = send_result {
        if let Some(media) = &registered {
          let queued = media_deletion_queue::table
            .find(media.id)
            .first::<MediaDeletionQueueRow>(conn)
            .await
            .optional()?;
          if queued.is_some() {
            MediaDeletionQueueRow::record_attempt_in_conn(conn, media.id, Some(&error)).await?;
          }
        }
        return Ok((QueuedMediaDeletionOutcome::Missing, Some(error)));
      }
      if let Some(media) = registered {
        diesel::delete(media_object::table.find(media.id))
          .execute(conn)
          .await?;
        Ok((QueuedMediaDeletionOutcome::Deleted, None))
      } else {
        Ok((QueuedMediaDeletionOutcome::Missing, None))
      }
    })
    .await?;
  if let Some(error) = http_error {
    return Err(LemmyErrorType::Unknown(error).into());
  }
  Ok(outcome)
}

/// Retrieves the image with local pict-rs and generates a thumbnail. Returns the thumbnail url.
async fn generate_pictrs_thumbnail(
  post: &Post,
  image_url: &Url,
  local_site: &LocalSite,
  context: &Data<LemmyContext>,
) -> LemmyResult<Option<String>> {
  context.is_valid_ip(image_url).await?;
  match local_site.image_mode {
    ImageMode::None | ImageMode::ProxyAllImages => return Ok(None),
    _ => {}
  };

  // fetch remote non-pictrs images for persistent thumbnail link
  let fetch_url = format!(
    "{}image/download?url={}&resize={}",
    context.settings().pictrs()?.url,
    encode(image_url.as_str()),
    local_site.image_max_thumbnail_size
  );

  let res = context
    .pictrs_client()
    .get(&fetch_url)
    .timeout(REQWEST_TIMEOUT)
    .send()
    .await?
    .error_for_status()?
    .json::<PictrsResponse>()
    .await?;

  let image = res
    .files
    .first()
    .ok_or(LemmyErrorType::PictrsResponseError(res.msg))?;

  // Thumbnails share the same content-addressed media store as uploads, so every site that can
  // see the post can fetch the thumbnail from its own hostname.
  let source_hash = image_url.to_string();
  let media_form = MediaObjectInsertForm {
    content_hash: format!("thumbnail:{source_hash}"),
    canonical_pictrs_alias: image.file.clone(),
    size_bytes: 0,
    width: image.details.width.into(),
    height: image.details.height.into(),
    content_type: image.details.content_type.clone(),
    blurhash: image.details.blurhash.clone(),
  };
  let (media, created) = register_uploaded_media(
    &media_form,
    local_site.id,
    Some(post.creator_id),
    Some(post.id),
    "post_thumbnail",
    context,
  )
  .await?;
  if !created && media.canonical_pictrs_alias != image.file {
    delete_image_alias(&image.file, context).await.ok();
  }
  let details_form = image
    .details
    .build_image_details_form(image_url, Some(source_hash.clone()));
  ImageDetails::create(&mut context.pool(), &details_form).await?;
  PostThumbnailSource::upsert(
    &mut context.pool(),
    &PostThumbnailSourceForm {
      post_id: post.id,
      source_hash,
      pictrs_alias: Some(media.canonical_pictrs_alias.clone()),
    },
  )
  .await?;

  Ok(Some(media.canonical_pictrs_alias))
}

/// Fetches the image details for pictrs proxied images
///
/// We don't need to check for image mode, as that's already been done
pub async fn fetch_pictrs_proxied_image_details(
  image_url: &Url,
  context: &Data<LemmyContext>,
) -> LemmyResult<PictrsFileDetails> {
  context.is_valid_ip(image_url).await?;
  let pictrs_url = context.settings().pictrs()?.url;
  let encoded_image_url = encode(image_url.as_str());

  // Pictrs needs you to fetch the proxied image before you can fetch the details
  let proxy_url = format!("{pictrs_url}image/original?proxy={encoded_image_url}");

  context
    .pictrs_client()
    .get(&proxy_url)
    .timeout(REQWEST_TIMEOUT)
    .send()
    .await?
    .error_for_status()
    .with_lemmy_type(LemmyErrorType::NotAnImageType)?;

  let details_url = format!("{pictrs_url}image/details/original?proxy={encoded_image_url}");

  let res = context
    .pictrs_client()
    .get(&details_url)
    .timeout(REQWEST_TIMEOUT)
    .send()
    .await?
    .error_for_status()?
    .json()
    .await?;

  Ok(res)
}

// TODO: get rid of this by reading content type from db

async fn is_image_content_type(client: &ClientWithMiddleware, url: &Url) -> LemmyResult<()> {
  let response = client.get(url.as_str()).send().await?;
  if response
    .headers()
    .get("Content-Type")
    .ok_or(LemmyErrorType::NoContentTypeHeader)?
    .to_str()?
    .starts_with("image/")
  {
    Ok(())
  } else {
    Err(LemmyErrorType::NotAnImageType.into())
  }
}

#[cfg(test)]
mod tests {

  use crate::{
    context::LemmyContext,
    request::{delete_queued_image_alias, extract_opengraph_data, fetch_link_metadata},
  };
  use diesel_async::RunQueryDsl;
  use lemmy_db_schema::{
    source::{
      media::{MediaObject, MediaObjectInsertForm, MediaReference, MediaReferenceInsertForm},
      person::Person,
    },
    test_data::TestData,
  };
  use lemmy_diesel_utils::{connection::get_conn, traits::Crud};
  use lemmy_utils::error::LemmyResult;
  use pretty_assertions::assert_eq;
  use serial_test::serial;
  use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
  };
  use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
  };
  use url::Url;

  // These helped with testing
  #[tokio::test]
  #[serial]
  #[expect(clippy::unwrap_used)]
  async fn test_link_metadata() -> LemmyResult<()> {
    let context = LemmyContext::init_test_context().await;
    let sample_url = Url::parse("https://gitlab.com/IzzyOnDroid/repo/-/wikis/FAQ")?;
    let sample_res = fetch_link_metadata(&sample_url, &context, false).await?;
    assert_eq!(
      Some("FAQ · Wiki · IzzyOnDroid / repo · GitLab".to_string()),
      sample_res.opengraph_data.title
    );
    assert_eq!(
      Some("The F-Droid compatible repo at https://apt.izzysoft.de/fdroid/".to_string()),
      sample_res.opengraph_data.description
    );
    assert!(
      sample_res
        .opengraph_data
        .image
        .unwrap()
        .to_string()
        .starts_with("https://gitlab.com/uploads/-/system/project/avatar/")
    );
    assert_eq!(None, sample_res.opengraph_data.embed_video_url);
    assert_eq!(
      Some(mime::TEXT_HTML_UTF_8.to_string()),
      sample_res.content_type
    );

    Ok(())
  }

  #[test]
  fn test_resolve_image_url() -> LemmyResult<()> {
    // url that lists the opengraph fields
    let url = Url::parse("https://example.com/one/two.html")?;

    // root relative url
    let html_bytes = b"<!DOCTYPE html><html><head><meta property='og:image' content='/image.jpg'></head><body></body></html>";
    let metadata = extract_opengraph_data(html_bytes, &url)?;
    assert_eq!(
      metadata.image,
      Some(Url::parse("https://example.com/image.jpg")?.into())
    );

    // base relative url
    let html_bytes = b"<!DOCTYPE html><html><head><meta property='og:image' content='image.jpg'></head><body></body></html>";
    let metadata = extract_opengraph_data(html_bytes, &url)?;
    assert_eq!(
      metadata.image,
      Some(Url::parse("https://example.com/one/image.jpg")?.into())
    );

    // absolute url
    let html_bytes = b"<!DOCTYPE html><html><head><meta property='og:image' content='https://cdn.host.com/image.jpg'></head><body></body></html>";
    let metadata = extract_opengraph_data(html_bytes, &url)?;
    assert_eq!(
      metadata.image,
      Some(Url::parse("https://cdn.host.com/image.jpg")?.into())
    );

    // protocol relative url
    let html_bytes = b"<!DOCTYPE html><html><head><meta property='og:image' content='//example.com/image.jpg'></head><body></body></html>";
    let metadata = extract_opengraph_data(html_bytes, &url)?;
    assert_eq!(
      metadata.image,
      Some(Url::parse("https://example.com/image.jpg")?.into())
    );

    // image width and height
    let html_bytes = b"<!DOCTYPE html><html><head><meta property='og:image' content='/image.jpg'><meta property='og:image:width' content='400' /><meta property='og:image:height' content='200' /></head><body></body></html>";
    let metadata = extract_opengraph_data(html_bytes, &url)?;
    assert_eq!(
      (metadata.image_width, metadata.image_height),
      (Some(400), Some(200))
    );

    // Empty urls shouldn't return anything
    let html_bytes = b"<!DOCTYPE html><html><head><meta property='og:image' content=''></head><body></body></html>";
    let metadata = extract_opengraph_data(html_bytes, &url)?;
    assert_eq!(metadata.image, None);

    Ok(())
  }

  #[tokio::test]
  #[serial]
  async fn queued_media_deletion_survives_storage_failure() -> LemmyResult<()> {
    let Ok(port) = std::env::var("LEMMY_TEST_PICTRS_PORT") else {
      return Ok(());
    };
    let port: u16 = port.parse()?;
    let should_fail = Arc::new(AtomicBool::new(true));
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    let listener_fail = should_fail.clone();
    tokio::spawn(async move {
      loop {
        let Ok((mut socket, _)) = listener.accept().await else {
          break;
        };
        let fail = listener_fail.clone();
        tokio::spawn(async move {
          let mut request = [0u8; 2048];
          let _ = socket.read(&mut request).await;
          let response = if AtomicBool::load(&fail, Ordering::SeqCst) {
            "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
          } else {
            "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
          };
          let _ = socket.write_all(response.as_bytes()).await;
        });
      }
    });

    let context = LemmyContext::init_test_context().await;
    let pool = &mut context.pool();
    let data = TestData::create(pool).await?;
    let unique = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let conn = &mut get_conn(pool).await?;
    diesel::sql_query("UPDATE media_reference_backfill_state SET completed = true")
      .execute(conn)
      .await?;
    let alias = format!("storage-failure-{unique}.png");
    let media = MediaObject::create_or_read(
      pool,
      &MediaObjectInsertForm {
        content_hash: format!("storage-failure-{unique}"),
        canonical_pictrs_alias: alias.clone(),
        size_bytes: 1,
        width: 1,
        height: 1,
        content_type: "image/png".into(),
        blurhash: None,
      },
    )
    .await?
    .0;
    MediaReference::ensure(
      pool,
      &MediaReferenceInsertForm {
        local_site_id: data.local_site.id,
        media_id: media.id,
        owner_person_id: Some(data.person.id),
        post_id: None,
        purpose: "other".into(),
      },
    )
    .await?;
    assert!(
      MediaReference::delete_for_site(pool, &alias, data.local_site.id, Some(data.person.id))
        .await?
    );
    assert!(delete_queued_image_alias(&alias, &context).await.is_err());
    assert!(MediaObject::deletion_queued(pool, media.id).await?);
    assert!(MediaObject::read_by_alias(pool, &alias).await?.is_some());

    should_fail.store(false, Ordering::SeqCst);
    let restarted = LemmyContext::init_test_context().await;
    delete_queued_image_alias(&alias, &restarted).await?;
    assert!(MediaObject::read_by_alias(pool, &alias).await?.is_none());
    assert!(!MediaObject::deletion_queued(pool, media.id).await?);

    let conn = &mut get_conn(pool).await?;
    diesel::sql_query("UPDATE media_reference_backfill_state SET completed = false")
      .execute(conn)
      .await?;
    Person::delete(pool, data.person.id).await?;
    data.delete(pool).await
  }
}
