use crate::{util::CancellableTask, worker::InstanceWorker};
use lemmy_api_utils::{context::LemmyContext, federation_config::FederationConfigProvider};
use lemmy_db_schema::source::instance::Instance;
use lemmy_db_schema_file::{InstanceId, newtypes::LocalSiteId};
use lemmy_db_views_site::SiteView;
use lemmy_utils::{error::LemmyResult, settings::structs::FederationWorkerConfig};
use stats::receive_print_stats;
use std::{
  collections::{HashMap, HashSet},
  sync::Arc,
  time::Duration,
};
use tokio::{
  sync::mpsc::{UnboundedSender, unbounded_channel},
  task::JoinHandle,
  time::sleep,
};
use tokio_util::sync::CancellationToken;
use tracing::info;
use util::FederationQueueStateWithDomain;

mod inboxes;
mod send;
mod stats;
mod util;
mod worker;

static WORKER_EXIT_TIMEOUT: Duration = Duration::from_secs(30);
#[cfg(test)]
pub(crate) static TEST_LOCK: std::sync::LazyLock<std::sync::Arc<tokio::sync::Mutex<()>>> =
  std::sync::LazyLock::new(|| std::sync::Arc::new(tokio::sync::Mutex::new(())));
#[cfg(debug_assertions)]
static INSTANCES_RECHECK_DELAY: Duration = Duration::from_secs(5);
#[cfg(not(debug_assertions))]
static INSTANCES_RECHECK_DELAY: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub struct Opts {
  /// how many processes you are starting in total
  pub process_count: i32,
  /// the index of this process (1-based: 1 - process_count)
  pub process_index: i32,
}

pub struct SendManager {
  opts: Opts,
  workers: HashMap<(LocalSiteId, InstanceId), CancellableTask>,
  context: LemmyContext,
  configs: Arc<dyn FederationConfigProvider>,
  stats_sender: UnboundedSender<FederationQueueStateWithDomain>,
  exit_print: JoinHandle<()>,
  federation_worker_config: FederationWorkerConfig,
}

impl SendManager {
  fn new(
    opts: Opts,
    context: LemmyContext,
    configs: Arc<dyn FederationConfigProvider>,
    federation_worker_config: FederationWorkerConfig,
  ) -> Self {
    assert!(opts.process_count > 0);
    assert!(opts.process_index > 0);
    assert!(opts.process_index <= opts.process_count);

    let (stats_sender, stats_receiver) = unbounded_channel();
    Self {
      opts,
      workers: HashMap::new(),
      stats_sender,
      exit_print: tokio::spawn(receive_print_stats(
        context.inner_pool().clone(),
        stats_receiver,
      )),
      context,
      configs,
      federation_worker_config,
    }
  }

  pub fn run(
    opts: Opts,
    context: LemmyContext,
    configs: Arc<dyn FederationConfigProvider>,
    config: FederationWorkerConfig,
  ) -> CancellableTask {
    CancellableTask::spawn(WORKER_EXIT_TIMEOUT, move |cancel| {
      let opts = opts.clone();
      let config = config.clone();
      let context = context.clone();
      let mut manager = Self::new(opts, context, configs.clone(), config);
      async move {
        let result = manager.do_loop(cancel).await;
        // the loop function will only return if there is (a) an internal error (e.g. db connection
        // failure) or (b) it was cancelled from outside.
        if let Err(e) = result {
          // don't let this error bubble up, just log it, so the below cancel function will run
          // regardless
          tracing::error!("SendManager failed: {e}");
        }
        // cancel all the dependent workers as well to ensure they don't get orphaned and keep
        // running.
        manager.cancel().await?;
        LemmyResult::Ok(())
        // if the task was not intentionally cancelled, then this whole lambda will be run again by
        // CancellableTask after this
      }
    })
  }

  async fn do_loop(&mut self, cancel: CancellationToken) -> LemmyResult<()> {
    let process_index = self.opts.process_index - 1;
    info!(
      "Starting federation workers for process count {} and index {}",
      self.opts.process_count, process_index
    );
    let mut pool = self.context.pool();
    let change_notifier = self.configs.change_notifier();
    loop {
      let mut total_count = 0;
      let mut dead_count = 0;
      let mut disallowed_count = 0;
      let sites = SiteView::read_all_enabled(&mut pool).await?;
      let active_site_ids: HashSet<LocalSiteId> =
        sites.iter().map(|site| site.local_site.id).collect();
      let stale_workers: Vec<(LocalSiteId, InstanceId)> = self
        .workers
        .keys()
        .filter(|(local_site_id, _)| !active_site_ids.contains(local_site_id))
        .copied()
        .collect();
      for key in stale_workers {
        if let Some(worker) = self.workers.remove(&key)
          && let Err(e) = worker.cancel().await
        {
          tracing::error!("error stopping worker: {e}");
        }
      }
      for site_view in &sites {
        let local_site_id = site_view.local_site.id;
        let site_config = self.configs.get_or_build(site_view).await?;
        let local_domain = site_config.domain();
        for (instance, allowed, is_dead) in
          Instance::read_federated_with_blocked_and_dead(&mut pool, local_site_id).await?
        {
          if instance.domain == local_domain {
            continue;
          }
          if instance.id.inner() % self.opts.process_count != process_index {
            continue;
          }
          total_count += 1;
          if !allowed {
            disallowed_count += 1;
          }
          if is_dead {
            dead_count += 1;
          }
          let should_federate = allowed && !is_dead;
          let key = (local_site_id, instance.id);
          if should_federate {
            if self.workers.contains_key(&key) {
              continue;
            }
            let site_config = site_config.clone();
            let stats_sender = self.stats_sender.clone();
            let federation_worker_config = self.federation_worker_config.clone();

            self.workers.insert(
              key,
              CancellableTask::spawn(WORKER_EXIT_TIMEOUT, move |stop| {
                let instance = instance.clone();
                InstanceWorker::init_and_loop(
                  instance,
                  local_site_id,
                  site_config.clone(),
                  federation_worker_config.clone(),
                  stop,
                  stats_sender.clone(),
                )
              }),
            );
          } else if let Some(worker) = self.workers.remove(&key)
            && let Err(e) = worker.cancel().await
          {
            tracing::error!("error stopping worker: {e}");
          }
        }
      }
      let worker_count = self.workers.len();
      tracing::info!(
        "Federating to {worker_count}/{total_count} instances ({dead_count} dead, {disallowed_count} disallowed)"
      );
      tokio::select! {
        () = sleep(INSTANCES_RECHECK_DELAY) => {},
        _ = async {
          if let Some(notifier) = &change_notifier {
            notifier.notified().await;
          } else {
            std::future::pending::<()>().await;
          }
        } => {},
        _ = cancel.cancelled() => { return Ok(()) }
      }
    }
  }

  pub async fn cancel(self) -> LemmyResult<()> {
    drop(self.stats_sender);
    tracing::warn!(
      "Waiting for {} workers ({:.2?} max)",
      self.workers.len(),
      WORKER_EXIT_TIMEOUT
    );
    // the cancel futures need to be awaited concurrently for the shutdown processes to be triggered
    // concurrently
    futures::future::join_all(
      self
        .workers
        .into_values()
        .map(util::CancellableTask::cancel),
    )
    .await;
    self.exit_print.await?;
    Ok(())
  }
}

#[cfg(test)]
#[expect(clippy::unwrap_used)]
#[expect(clippy::indexing_slicing)]
mod test {

  use super::*;
  use activitypub_federation::config::{Data, FederationConfig};
  use chrono::DateTime;
  use lemmy_db_schema::source::{
    federation_allowlist::{FederationAllowList, FederationAllowListForm},
    federation_blocklist::{FederationBlockList, FederationBlockListForm},
    instance::InstanceForm,
    local_site::{LocalSite, LocalSiteInsertForm},
    local_site_rate_limit::{LocalSiteRateLimit, LocalSiteRateLimitInsertForm},
    person::{Person, PersonInsertForm},
    site::{Site, SiteUpsertForm},
  };
  use lemmy_db_schema_file::newtypes::LocalSiteId;
  use lemmy_diesel_utils::traits::Crud;
  use lemmy_utils::error::LemmyError;
  use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
  };
  use tokio::spawn;

  struct TestConfigProvider {
    config: FederationConfig<LemmyContext>,
  }

  #[async_trait::async_trait]
  impl FederationConfigProvider for TestConfigProvider {
    async fn get_or_build(
      &self,
      _site_view: &SiteView,
    ) -> LemmyResult<FederationConfig<LemmyContext>> {
      Ok(self.config.clone())
    }

    async fn invalidate(&self, _local_site_id: LocalSiteId) {}

    async fn invalidate_all(&self) {}
  }

  struct TestData {
    send_manager: SendManager,
    context: Data<LemmyContext>,
    instances: Vec<Instance>,
    local_site_id: LocalSiteId,
    _test_lock: tokio::sync::OwnedMutexGuard<()>,
  }
  impl TestData {
    async fn init(process_count: i32, process_index: i32) -> LemmyResult<Self> {
      let test_lock = crate::TEST_LOCK.clone().lock_owned().await;
      let context = LemmyContext::init_test_context().await;
      let opts = Opts {
        process_count,
        process_index,
      };
      let federation_config = FederationConfig::builder()
        .domain("local.com")
        .app_data(context.app_data().clone())
        .build()
        .await?;
      let concurrent_sends_per_instance = std::env::var("LEMMY_TEST_FEDERATION_CONCURRENT_SENDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);

      let federation_worker_config = FederationWorkerConfig {
        concurrent_sends_per_instance,
      };
      let pool = &mut context.pool();
      Instance::delete_all(pool).await?;
      let local_instance = Instance::read_or_create(pool, "local.com").await?;
      let site = Site::create(
        pool,
        &SiteUpsertForm::new("local test".into(), local_instance.id),
      )
      .await?;
      let system = Person::create(
        pool,
        &PersonInsertForm::test_form(local_instance.id, "local_system"),
      )
      .await?;
      let local_site = LocalSite::create(
        pool,
        &LocalSiteInsertForm::new(site.id, system.id, local_instance.domain.clone()),
      )
      .await?;
      LocalSiteRateLimit::create(pool, &LocalSiteRateLimitInsertForm::new(local_site.id)).await?;
      let instances = vec![
        Instance::read_or_create(pool, "alpha.com").await?,
        Instance::read_or_create(pool, "beta.com").await?,
        Instance::read_or_create(pool, "gamma.com").await?,
      ];

      let provider: Arc<dyn FederationConfigProvider> = Arc::new(TestConfigProvider {
        config: federation_config,
      });
      let send_manager = SendManager::new(
        opts,
        context.app_data().clone(),
        provider,
        federation_worker_config,
      );
      Ok(Self {
        send_manager,
        context,
        instances,
        local_site_id: local_site.id,
        _test_lock: test_lock,
      })
    }

    async fn run(&mut self) -> LemmyResult<()> {
      // start it and cancel after workers are running
      let cancel = CancellationToken::new();
      let cancel_ = cancel.clone();
      spawn(async move {
        sleep(Duration::from_millis(100)).await;
        cancel_.cancel();
      });
      self.send_manager.do_loop(cancel.clone()).await?;
      Ok(())
    }

    async fn cleanup(self) -> LemmyResult<()> {
      self.send_manager.cancel().await?;
      Instance::delete_all(&mut self.context.pool()).await?;
      Ok(())
    }
  }

  /// Basic test with default params and only active/allowed instances
  #[tokio::test]
  async fn test_send_manager() -> LemmyResult<()> {
    let mut data = TestData::init(1, 1).await?;

    data.run().await?;
    assert_eq!(3, data.send_manager.workers.len());
    let workers: HashSet<_> = data
      .send_manager
      .workers
      .keys()
      .map(|(_, instance_id)| *instance_id)
      .collect();
    let instances: HashSet<_> = data.instances.iter().map(|i| i.id).collect();
    assert_eq!(instances, workers);

    data.cleanup().await?;
    Ok(())
  }

  /// Running with multiple processes should start correct workers
  #[tokio::test]
  async fn test_send_manager_processes() -> LemmyResult<()> {
    let active = Arc::new(Mutex::new(vec![]));
    let execute = |count, index, active: Arc<Mutex<Vec<(LocalSiteId, InstanceId)>>>| async move {
      let mut data = TestData::init(count, index).await?;
      data.run().await?;
      assert_eq!(1, data.send_manager.workers.len());
      for k in data.send_manager.workers.keys() {
        active.lock().unwrap().push(*k);
      }
      data.cleanup().await?;
      Ok::<(), LemmyError>(())
    };
    execute(3, 1, active.clone()).await?;
    execute(3, 2, active.clone()).await?;
    execute(3, 3, active.clone()).await?;

    // Should run exactly three workers
    assert_eq!(3, active.lock().unwrap().len());

    Ok(())
  }

  /// Use blocklist, should not send to blocked instances
  #[tokio::test]
  async fn test_send_manager_blocked() -> LemmyResult<()> {
    let mut data = TestData::init(1, 1).await?;

    let instance_id = data.instances[0].id;
    let form = PersonInsertForm::new("tim".to_string(), String::new(), instance_id);
    let person = Person::create(&mut data.context.pool(), &form).await?;
    let form = FederationBlockListForm::new(instance_id, data.local_site_id, None);
    FederationBlockList::block(&mut data.context.pool(), &form).await?;
    data.run().await?;
    let workers = &data.send_manager.workers;
    assert_eq!(2, workers.len());
    assert!(workers.contains_key(&(data.local_site_id, data.instances[1].id)));
    assert!(workers.contains_key(&(data.local_site_id, data.instances[2].id)));

    Person::delete(&mut data.context.pool(), person.id).await?;
    data.cleanup().await?;
    Ok(())
  }

  #[tokio::test]
  async fn send_manager_tracks_site_disabled_state() -> LemmyResult<()> {
    use diesel::{ExpressionMethods, QueryDsl, dsl::update};
    use diesel_async::RunQueryDsl;
    use lemmy_db_schema_file::schema::local_site;
    use lemmy_diesel_utils::connection::get_conn;

    let mut data = TestData::init(1, 1).await?;
    data.run().await?;
    assert_eq!(3, data.send_manager.workers.len());

    {
      let mut pool = data.context.app_data().pool();
      let conn = &mut get_conn(&mut pool).await?;
      update(local_site::table.find(data.local_site_id))
        .set(local_site::disabled.eq(true))
        .execute(conn)
        .await?;
    }
    data.run().await?;
    assert!(data.send_manager.workers.is_empty());

    {
      let mut pool = data.context.app_data().pool();
      let conn = &mut get_conn(&mut pool).await?;
      update(local_site::table.find(data.local_site_id))
        .set(local_site::disabled.eq(false))
        .execute(conn)
        .await?;
    }
    data.run().await?;
    assert_eq!(3, data.send_manager.workers.len());

    data.cleanup().await?;
    Ok(())
  }

  #[tokio::test]
  async fn send_manager_skips_globally_denied_instances() -> LemmyResult<()> {
    use lemmy_db_schema::source::installation_instance_denylist::{
      InstallationInstanceDenylist, InstallationInstanceDenylistInsertForm,
    };

    let mut data = TestData::init(1, 1).await?;
    let denied_instance_id = data.instances[0].id;
    let denial = InstallationInstanceDenylist::create(
      &mut data.context.pool(),
      &InstallationInstanceDenylistInsertForm {
        domain: data.instances[0].domain.clone(),
        reason: "test".to_string(),
        expires_at: None,
        created_by: None,
      },
    )
    .await?;
    data.run().await?;
    assert_eq!(2, data.send_manager.workers.len());
    assert!(
      !data
        .send_manager
        .workers
        .keys()
        .any(|(_, instance_id)| *instance_id == denied_instance_id)
    );
    InstallationInstanceDenylist::delete(&mut data.context.pool(), denial.id).await?;
    data.cleanup().await?;
    Ok(())
  }

  /// Use allowlist, should only send to allowed instance
  #[tokio::test]
  async fn test_send_manager_allowed() -> LemmyResult<()> {
    let mut data = TestData::init(1, 1).await?;

    let instance_id = data.instances[0].id;
    let form = PersonInsertForm::new("tim".to_string(), String::new(), instance_id);
    let person = Person::create(&mut data.context.pool(), &form).await?;
    let form = FederationAllowListForm::new(data.instances[0].id, data.local_site_id);
    FederationAllowList::allow(&mut data.context.pool(), &form).await?;
    data.run().await?;
    let workers = &data.send_manager.workers;
    assert_eq!(1, workers.len());
    assert!(workers.contains_key(&(data.local_site_id, data.instances[0].id)));

    Person::delete(&mut data.context.pool(), person.id).await?;
    data.cleanup().await?;
    Ok(())
  }

  /// Mark instance as dead, there should be no worker created for it
  #[tokio::test]
  async fn test_send_manager_dead() -> LemmyResult<()> {
    let mut data = TestData::init(1, 1).await?;

    let instance = &data.instances[0];
    let form = InstanceForm {
      updated_at: DateTime::from_timestamp(0, 0),
      ..InstanceForm::new(instance.domain.clone())
    };
    Instance::update(&mut data.context.pool(), instance.id, form).await?;

    data.run().await?;
    let workers = &data.send_manager.workers;
    assert_eq!(2, workers.len());
    assert!(workers.contains_key(&(data.local_site_id, data.instances[1].id)));
    assert!(workers.contains_key(&(data.local_site_id, data.instances[2].id)));

    data.cleanup().await?;
    Ok(())
  }
}
