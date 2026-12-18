/// Path prefix for installation administration endpoints.
pub const INSTALLATION_ADMIN_PATH_PREFIX: &str = "/api/v4/installation";

/// Returns true for the installation administration path and its descendants.
pub fn is_installation_admin_path(path: &str) -> bool {
  path == INSTALLATION_ADMIN_PATH_PREFIX
    || path
      .strip_prefix(INSTALLATION_ADMIN_PATH_PREFIX)
      .is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
  use super::is_installation_admin_path;

  #[test]
  fn matches_installation_paths_only() {
    assert!(is_installation_admin_path("/api/v4/installation"));
    assert!(is_installation_admin_path("/api/v4/installation/login"));
    assert!(!is_installation_admin_path("/api/v4/installationx"));
    assert!(!is_installation_admin_path("/api/v4/site"));
  }
}
