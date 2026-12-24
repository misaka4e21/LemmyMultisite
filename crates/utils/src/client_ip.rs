use crate::settings::SETTINGS;
use actix_web::HttpRequest;
use ipnet::IpNet;
use std::{
  net::{IpAddr, SocketAddr},
  str::FromStr,
};

/// Return the peer IP, or the forwarded client IP only when the direct peer is an explicitly
/// configured trusted proxy. Untrusted peers cannot influence the result with forwarding headers.
pub fn trusted_client_ip(req: &HttpRequest) -> Option<IpAddr> {
  let peer = req.peer_addr()?.ip();
  let trusted = SETTINGS
    .trusted_proxies()
    .iter()
    .any(|network| network.contains(&peer));
  select_client_ip(peer, req, trusted)
}

fn select_client_ip(req_peer: IpAddr, req: &HttpRequest, trusted: bool) -> Option<IpAddr> {
  if !trusted {
    return Some(req_peer);
  }
  let mut values = req.headers().get_all("x-forwarded-for");
  let Some(value) = values.next() else {
    return Some(req_peer);
  };
  if values.next().is_some() {
    return Some(req_peer);
  }
  value
    .to_str()
    .ok()
    .and_then(parse_single_address)
    .or(Some(req_peer))
}

pub fn is_trusted_proxy(ip: IpAddr, trusted_proxies: &[IpNet]) -> bool {
  trusted_proxies.iter().any(|network| network.contains(&ip))
}

fn parse_single_address(raw: &str) -> Option<IpAddr> {
  let raw = raw.trim();
  if raw.is_empty() || raw.contains(',') || raw.chars().any(char::is_whitespace) {
    return None;
  }
  IpAddr::from_str(raw)
    .ok()
    .or_else(|| SocketAddr::from_str(raw).ok().map(|socket| socket.ip()))
}

#[cfg(test)]
#[expect(clippy::expect_used)]
mod tests {
  use super::*;
  use actix_web::test::TestRequest;
  use ipnet::IpNet;

  #[test]
  fn forwarded_address_requires_a_single_clean_value() {
    assert_eq!(
      parse_single_address("203.0.113.7"),
      Some("203.0.113.7".parse().expect("ip"))
    );
    assert_eq!(
      parse_single_address("203.0.113.7:443"),
      Some("203.0.113.7".parse().expect("ip"))
    );
    assert_eq!(parse_single_address("203.0.113.7, 10.0.0.1"), None);
    assert_eq!(parse_single_address("not-an-ip"), None);
  }

  #[test]
  fn untrusted_peer_ignores_forwarded_header() {
    let req = TestRequest::default()
      .peer_addr("203.0.113.20:1234".parse().expect("socket"))
      .insert_header(("x-forwarded-for", "203.0.113.10"))
      .to_http_request();
    let peer = "203.0.113.20".parse().expect("ip");
    assert_eq!(select_client_ip(peer, &req, false), Some(peer));
  }

  #[test]
  fn trusted_proxy_cidr_contains_peer() {
    let networks: Vec<IpNet> = vec!["10.0.0.0/8".parse().expect("cidr")];
    assert!(is_trusted_proxy("10.0.0.2".parse().expect("ip"), &networks));
    assert!(!is_trusted_proxy("203.0.113.2".parse().expect("ip"), &networks));
  }
}
