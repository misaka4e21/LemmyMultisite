use crate::rate_limit::{
  backend::LemmyBackend,
  input::{LemmyInput, LemmyInputFuture, raw_ip_key},
};
use actix_extensible_rate_limit::{RateLimiter, backend::SimpleOutput};
use actix_web::{HttpMessage, dev::ServiceRequest};
use enum_map::{EnumMap, enum_map};
use lemmy_db_schema_file::newtypes::LocalSiteId;
use std::future::ready;
use strum::{AsRefStr, Display};

mod backend;
mod input;

#[derive(Debug, enum_map::Enum, Copy, Clone, Display, AsRefStr, Eq, PartialEq, Hash)]
pub enum ActionType {
  Message,
  Register,
  Post,
  Image,
  Comment,
  Search,
  ImportUserSettings,
  ResendVerificationEmail,
  InstallationMessage,
  InstallationLogin,
}

#[derive(PartialEq, Debug, Copy, Clone)]
pub struct BucketConfig {
  pub max_requests: u32,
  pub interval: u32,
}

#[derive(Clone)]
pub struct RateLimit {
  backend: LemmyBackend,
}

impl RateLimit {
  pub fn default_config() -> EnumMap<ActionType, BucketConfig> {
    enum_map! {
      ActionType::Message => BucketConfig { max_requests: 180, interval: 60 },
      ActionType::Post => BucketConfig { max_requests: 6, interval: 600 },
      ActionType::Register => BucketConfig { max_requests: 3, interval: 3600 },
      ActionType::Image => BucketConfig { max_requests: 6, interval: 3600 },
      ActionType::Comment => BucketConfig { max_requests: 6, interval: 600 },
      ActionType::Search => BucketConfig { max_requests: 60, interval: 600 },
      ActionType::ImportUserSettings => BucketConfig { max_requests: 3, interval: 24 * 60 * 60 },
      ActionType::ResendVerificationEmail => BucketConfig { max_requests: 10, interval: 3600 },
      ActionType::InstallationMessage => BucketConfig { max_requests: 120, interval: 60 },
      ActionType::InstallationLogin => BucketConfig { max_requests: 10, interval: 900 },
    }
  }

  pub fn new(configs: EnumMap<ActionType, BucketConfig>) -> Self {
    let mut installation_configs = configs;
    installation_configs[ActionType::InstallationMessage] = BucketConfig {
      max_requests: 120,
      interval: 60,
    };
    installation_configs[ActionType::InstallationLogin] = BucketConfig {
      max_requests: 10,
      interval: 900,
    };
    let rate_limit = Self {
      backend: LemmyBackend::new(configs, true),
    };
    rate_limit.set_config_for_site(LocalSiteId(0), installation_configs);
    rate_limit
  }

  pub fn with_debug_config() -> Self {
    Self::new(enum_map! {
      ActionType::Message => BucketConfig {
        max_requests: 180,
        interval: 60,
      },
      ActionType::Post => BucketConfig {
        max_requests: 6,
        interval: 300,
      },
      ActionType::Register => BucketConfig {
        max_requests: 3,
        interval: 3600,
      },
      ActionType::Image => BucketConfig {
        max_requests: 6,
        interval: 3600,
      },
      ActionType::Comment => BucketConfig {
        max_requests: 6,
        interval: 600,
      },
      ActionType::Search => BucketConfig {
        max_requests: 60,
        interval: 600,
      },
      ActionType::ImportUserSettings => BucketConfig {
        max_requests: 1,
        interval: 24 * 60 * 60,
      },
      ActionType::ResendVerificationEmail => BucketConfig {
        max_requests: 10,
        interval: 3600,
      },
      ActionType::InstallationMessage => BucketConfig {
        max_requests: 120,
        interval: 60,
      },
      ActionType::InstallationLogin => BucketConfig {
        max_requests: 10,
        interval: 900,
      },
    })
  }

  pub fn set_config(&self, configs: EnumMap<ActionType, BucketConfig>) {
    self.set_config_for_site(LocalSiteId(1), configs);
  }

  #[expect(clippy::expect_used)]
  pub fn set_config_for_site(
    &self,
    local_site_id: LocalSiteId,
    configs: EnumMap<ActionType, BucketConfig>,
  ) {
    self
      .backend
      .configs
      .write()
      .expect("write rwlock")
      .insert(local_site_id, configs);
  }

  fn build_rate_limiter(
    &self,
    action_type: ActionType,
  ) -> RateLimiter<LemmyBackend, SimpleOutput, impl Fn(&ServiceRequest) -> LemmyInputFuture + 'static>
  {
    let input = new_input(action_type);

    RateLimiter::builder(self.backend.clone(), input)
      .add_headers()
      // rollback rate limit on any error 500
      .rollback_server_errors()
      .build()
  }

  pub fn message(
    &self,
  ) -> RateLimiter<LemmyBackend, SimpleOutput, impl Fn(&ServiceRequest) -> LemmyInputFuture + 'static>
  {
    self.build_rate_limiter(ActionType::Message)
  }

  pub fn search(
    &self,
  ) -> RateLimiter<LemmyBackend, SimpleOutput, impl Fn(&ServiceRequest) -> LemmyInputFuture + 'static>
  {
    self.build_rate_limiter(ActionType::Search)
  }
  pub fn register(
    &self,
  ) -> RateLimiter<LemmyBackend, SimpleOutput, impl Fn(&ServiceRequest) -> LemmyInputFuture + 'static>
  {
    self.build_rate_limiter(ActionType::Register)
  }

  pub fn resend_verification_email(
    &self,
  ) -> RateLimiter<LemmyBackend, SimpleOutput, impl Fn(&ServiceRequest) -> LemmyInputFuture + 'static>
  {
    self.build_rate_limiter(ActionType::ResendVerificationEmail)
  }

  pub fn post(
    &self,
  ) -> RateLimiter<LemmyBackend, SimpleOutput, impl Fn(&ServiceRequest) -> LemmyInputFuture + 'static>
  {
    self.build_rate_limiter(ActionType::Post)
  }
  pub fn image(
    &self,
  ) -> RateLimiter<LemmyBackend, SimpleOutput, impl Fn(&ServiceRequest) -> LemmyInputFuture + 'static>
  {
    self.build_rate_limiter(ActionType::Image)
  }
  pub fn comment(
    &self,
  ) -> RateLimiter<LemmyBackend, SimpleOutput, impl Fn(&ServiceRequest) -> LemmyInputFuture + 'static>
  {
    self.build_rate_limiter(ActionType::Comment)
  }
  pub fn import_user_settings(
    &self,
  ) -> RateLimiter<LemmyBackend, SimpleOutput, impl Fn(&ServiceRequest) -> LemmyInputFuture + 'static>
  {
    self.build_rate_limiter(ActionType::ImportUserSettings)
  }

  pub fn installation_login(
    &self,
  ) -> RateLimiter<LemmyBackend, SimpleOutput, impl Fn(&ServiceRequest) -> LemmyInputFuture + 'static>
  {
    self.build_rate_limiter(ActionType::InstallationLogin)
  }
}

fn new_input(action_type: ActionType) -> impl Fn(&ServiceRequest) -> LemmyInputFuture + 'static {
  move |req| {
    ready({
      let address = crate::client_ip::trusted_client_ip(req.request());
      let key = raw_ip_key(address.map(|ip| ip.to_string()).as_deref());
      let (local_site_id, action_type) =
        if crate::installation::is_installation_admin_path(req.path()) {
          let action_type = match action_type {
            ActionType::Message => ActionType::InstallationMessage,
            other => other,
          };
          (LocalSiteId(0), action_type)
        } else {
          (
            req
              .extensions()
              .get::<LocalSiteId>()
              .copied()
              .unwrap_or(LocalSiteId(1)),
            action_type,
          )
        };

      Ok(LemmyInput(key, local_site_id, action_type))
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use actix_web::{HttpMessage, test::TestRequest};

  #[actix_web::test]
  async fn installation_paths_use_reserved_rate_limit_scope() -> Result<(), actix_web::Error> {
    let req = TestRequest::default()
      .uri("/api/v4/installation/login")
      .to_srv_request();
    let input = new_input(ActionType::Message)(&req).await?;
    assert_eq!(input.1, LocalSiteId(0));
    assert_eq!(input.2, ActionType::InstallationMessage);

    let req = TestRequest::default()
      .uri("/api/v4/installation/login")
      .to_srv_request();
    let input = new_input(ActionType::InstallationLogin)(&req).await?;
    assert_eq!(input.1, LocalSiteId(0));
    assert_eq!(input.2, ActionType::InstallationLogin);

    let req = TestRequest::default().uri("/api/v4/site").to_srv_request();
    req.extensions_mut().insert(LocalSiteId(7));
    let input = new_input(ActionType::Message)(&req).await?;
    assert_eq!(input.1, LocalSiteId(7));
    assert_eq!(input.2, ActionType::Message);
    Ok(())
  }
}
