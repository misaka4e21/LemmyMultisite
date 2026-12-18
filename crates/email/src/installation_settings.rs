use lemmy_db_schema::source::installation_setting::{
  InstallationSetting, SETTING_SMTP_CONNECTION, SETTING_SMTP_FROM_ADDRESS,
};
use lemmy_diesel_utils::connection::{ActualDbPool, DbPool};
use lemmy_utils::error::{LemmyErrorType, LemmyResult};
use std::{
  sync::{LazyLock, RwLock},
  time::{Duration, Instant},
};

const CACHE_TTL: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstallationEmailConfig {
  pub smtp_connection: Option<String>,
  pub smtp_from_address: Option<String>,
}

struct CacheState {
  pool: Option<ActualDbPool>,
  config: InstallationEmailConfig,
  loaded_at: Option<Instant>,
}

static STATE: LazyLock<RwLock<CacheState>> = LazyLock::new(|| {
  RwLock::new(CacheState {
    pool: None,
    config: InstallationEmailConfig::default(),
    loaded_at: None,
  })
});

fn update_cache(state: &RwLock<CacheState>, config: InstallationEmailConfig) {
  if let Ok(mut guard) = state.write() {
    guard.config = config;
    guard.loaded_at = Some(Instant::now());
  }
}

pub async fn load_installation_email_config(
  pool: &mut DbPool<'_>,
) -> LemmyResult<InstallationEmailConfig> {
  Ok(InstallationEmailConfig {
    smtp_connection: InstallationSetting::get_value(pool, SETTING_SMTP_CONNECTION).await?,
    smtp_from_address: InstallationSetting::get_value(pool, SETTING_SMTP_FROM_ADDRESS).await?,
  })
}

pub async fn refresh_installation_email_config(
  pool: &mut DbPool<'_>,
) -> LemmyResult<InstallationEmailConfig> {
  let config = load_installation_email_config(pool).await?;
  update_cache(&STATE, config.clone());
  Ok(config)
}

/// Store the application pool and load installation email settings at startup.
pub async fn init_installation_email_cache(pool: ActualDbPool) -> LemmyResult<()> {
  if let Ok(mut guard) = STATE.write() {
    guard.pool = Some(pool.clone());
  }
  let mut db_pool = DbPool::Pool(&pool);
  refresh_installation_email_config(&mut db_pool).await?;
  Ok(())
}

/// Resolve the current installation email settings, refreshing from the database after the TTL.
pub async fn resolve_cached_installation_email_config() -> InstallationEmailConfig {
  let (cached, pool, needs_refresh) = match STATE.read() {
    Ok(guard) => (
      guard.config.clone(),
      guard.pool.clone(),
      guard
        .loaded_at
        .is_none_or(|loaded_at| loaded_at.elapsed() >= CACHE_TTL),
    ),
    Err(_) => (InstallationEmailConfig::default(), None, false),
  };
  if !needs_refresh {
    return cached;
  }
  let Some(pool) = pool else {
    return cached;
  };
  let mut db_pool = DbPool::Pool(&pool);
  match load_installation_email_config(&mut db_pool).await {
    Ok(config) => {
      update_cache(&STATE, config.clone());
      config
    }
    Err(_) => cached,
  }
}

pub fn validate_smtp_connection(connection: &str) -> LemmyResult<()> {
  let connection = connection.trim();
  if connection.is_empty() {
    return Err(LemmyErrorType::InvalidUrl.into());
  }
  lettre::AsyncSmtpTransport::<lettre::Tokio1Executor>::from_url(connection)
    .map_err(|_error| LemmyErrorType::InvalidUrl)?;
  Ok(())
}

pub fn validate_smtp_from_address(address: &str) -> LemmyResult<()> {
  let address = address.trim();
  address
    .parse::<lettre::Address>()
    .map_err(|_error| LemmyErrorType::InvalidEmailAddress(address.to_string()))?;
  Ok(())
}
