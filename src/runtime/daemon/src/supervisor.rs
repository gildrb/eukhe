mod accept_loop;
pub(crate) mod adoption;
mod boot_reap;
mod clients;
mod compaction_supervision;
mod create_reuse;
mod idle_shutdown;
mod interrupted_runs;
mod launch_budget;
mod liveness;
mod notes;
mod options;
mod recovery_pacing;
pub(crate) mod registry;
mod responsiveness;
pub(crate) mod restart_budget;
mod revival_gate;
mod root_identity;
mod routing;
mod sessions;
mod signal_drain;
mod signals_shutdown;
pub(crate) mod stop_cleanup;
pub(crate) mod subscribers;
mod worker_lifecycle;
mod worker_stderr;

use launch_budget::WORKER_AUTH_FLOOR_MS;
use signals_shutdown::daemon_closing_shutdown_event;
mod supervision;

#[cfg(all(test, target_os = "linux"))]
mod endpoint_holder_tests;
#[cfg(test)]
mod handshake_tests;
#[cfg(test)]
mod spawn_record_tests;
#[cfg(test)]
mod tests;

pub(crate) use options::ClientRouting;
pub use options::SupervisorOptions;
pub use sessions::saved_root_session_list;

pub(crate) use clients::client_command_payload;

pub(crate) use routing::{
  client_route, ROUTE_TIMEOUT_MS, SUMMARY_TIMEOUT_MS, WORKER_NOT_CONNECTED,
  WORKER_REQUEST_TIMEOUT_MS,
};

use worker_lifecycle::{probe_worker_socket, worker_connect_deadline};

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use eukhe_platform::transport::{connect_transport, TransportStream};
use eukhe_types::daemon::{
  DaemonCommand, DaemonOutbound, DaemonSessionLifecycle, DaemonWorkerDescriptor,
  DaemonWorkerLifecycle, DurableDaemonCreateCommand, SnapshotPurpose,
};
use serde_json::{json, Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Child;
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::descriptor::{
  create_command_payload, load_descriptors, persist_supervisor_config, persist_worker,
  persist_worker_at, PersistedSupervisorConfig, TempSync, SUPERVISOR_CONFIG_FILE_NAME,
};
use crate::paths;
use crate::protocol::{
  current_protocol_info, local_reply, parse_supervisor_command_line, response_failure,
  response_line, response_success, DaemonResponse, DaemonRuntimeIdentity, EnvelopeParseError,
  TypedCreateRejection, DAEMON_APP_VERSION, DAEMON_SCHEMA_ID, DAEMON_SCHEMA_REVISION,
};
use crate::snapshot_stream::{attach_client_capabilities, stream_attach, wants_chunked};
use crate::transport::backpressure::RouteAdmission;
use crate::workspace::saved_session_commands::{reservation_key, NameScope, NameUnavailable};
use crate::{socket, util};
use eukhe_platform::framing::{write_frame, PrivateFrameReader};
use eukhe_types::daemon::framing::DEFAULT_PRIVATE_FRAME_LIMITS;
use registry::{ResidentWorker, SessionRegistry, WorkerRegistration, WorkerReply, WorkerRequest};

pub struct Supervisor {
  pub(crate) options: SupervisorOptions,
  descriptor_dir: PathBuf,
  bound_socket_identity: std::sync::Mutex<Option<eukhe_types::daemon::SocketIdentity>>,
  worker_connect_budget: std::sync::Mutex<Option<Duration>>,
  pub(crate) session_bindings: crate::workspace::session_bindings::SessionBindingTable,
  pub(crate) opening_files:
    std::sync::Mutex<std::collections::HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
  pub(crate) boot_adoption: tokio::sync::watch::Sender<bool>,
  pub(crate) registry: SessionRegistry,
  pub(crate) events: broadcast::Sender<(ClientRouting, std::sync::Arc<Value>)>,
  pub(crate) session_subscribers: subscribers::SessionSubscribers,
  pub(crate) state_tree_subscribers: subscribers::SessionSubscribers,
  pub(crate) editor_subscribers: subscribers::SessionSubscribers,
  pub(crate) headless_parents: crate::headless_parent::HeadlessParents,
  pub(crate) roster: std::sync::Mutex<crate::observation::agent_roster::AgentRoster>,
  pub(crate) last_published_roster: std::sync::Mutex<
    std::collections::HashMap<String, crate::observation::supervisor_roster::PublishedRosterRow>,
  >,
  pub(crate) pending_registration_seeds: std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>,
  pub(crate) pending_session_names: std::sync::Mutex<std::collections::HashSet<String>>,
  pub(crate) shutting_down: AtomicBool,
  pub(crate) replacement_gate: idle_shutdown::ReplacementGate,
  shutdown_started: AtomicBool,
  shutdown_owner: std::sync::Mutex<Option<String>>,
  accept_exit: AtomicBool,
  shutdown_notify: tokio::sync::Notify,
  log: paths::RotatingLog,
  rlm_ledger: tokio::sync::Mutex<Option<std::sync::Arc<crate::rlm_ledger::RlmSpawnLedger>>>,
  pub(crate) input_pauses: crate::input_pause_lease::SupervisorPauseTable,
  pub(crate) passive_catalog:
    std::sync::Mutex<Option<crate::scheduling::scheduling_catalog::PassiveCatalogSnapshot>>,
  pub(crate) passive_scan_gate: tokio::sync::Mutex<()>,
  pub(crate) passive_scan_pending: std::sync::atomic::AtomicBool,
  pub(crate) passive_catalog_epoch: std::sync::atomic::AtomicU64,
  pub(crate) compaction_journal:
    std::sync::Mutex<compaction_supervision::TerminalCompactionJournal>,
  pub(crate) interrupted_runs: interrupted_runs::InterruptedRuns,
  chat_memory: std::sync::Mutex<Option<eukhe_core::session::memory::Memory>>,
  pub(crate) provider_admission: Arc<crate::models::provider_admission::SupervisorAdmission>,
}

impl Supervisor {
  /// # Errors
  pub fn new(options: SupervisorOptions) -> Result<Self> {
    paths::ensure_dir(&options.agent_dir)?;
    paths::ensure_dir(&paths::sessions_dir(&options.agent_dir)?)?;
    let descriptor_dir =
      crate::descriptor::descriptor_dir(&options.agent_dir, &options.socket_path);
    paths::ensure_dir(&descriptor_dir)?;
    persist_supervisor_config(
      &descriptor_dir.join(SUPERVISOR_CONFIG_FILE_NAME),
      &PersistedSupervisorConfig {
        version: 1,
        socket_path: options.socket_path.to_string_lossy().to_string(),
        default_session_dir: Some(
          paths::sessions_dir(&options.agent_dir)?
            .to_string_lossy()
            .to_string(),
        ),
      },
    )?;
    let (events, _) = broadcast::channel(crate::transport::backpressure::EVENT_RING_CAPACITY);
    let log = paths::RotatingLog::new(paths::daemon_log_path(
      &options.socket_path,
      &options.agent_dir,
    ));
    let compaction_journal = compaction_supervision::TerminalCompactionJournal::open(
      &descriptor_dir.join("compaction-supervision.jsonl"),
    )?;
    let provider_admission = Arc::new(crate::models::provider_admission::SupervisorAdmission::new(
      options.agent_dir.clone(),
    ));
    Ok(Supervisor {
      options,
      descriptor_dir,
      bound_socket_identity: std::sync::Mutex::new(None),
      worker_connect_budget: std::sync::Mutex::new(None),
      session_bindings: crate::workspace::session_bindings::SessionBindingTable::new(),
      opening_files: std::sync::Mutex::new(std::collections::HashMap::new()),
      boot_adoption: tokio::sync::watch::Sender::new(true),
      registry: SessionRegistry::new(),
      events,
      session_subscribers: subscribers::SessionSubscribers::new(),
      state_tree_subscribers: subscribers::SessionSubscribers::new(),
      editor_subscribers: subscribers::SessionSubscribers::new(),
      headless_parents: crate::headless_parent::HeadlessParents::default(),
      roster: std::sync::Mutex::new(crate::observation::agent_roster::AgentRoster::new()),
      last_published_roster: std::sync::Mutex::new(std::collections::HashMap::new()),
      pending_registration_seeds: std::sync::Mutex::new(Vec::new()),
      pending_session_names: std::sync::Mutex::new(std::collections::HashSet::new()),
      shutting_down: AtomicBool::new(false),
      replacement_gate: idle_shutdown::ReplacementGate::default(),
      shutdown_started: AtomicBool::new(false),
      shutdown_owner: std::sync::Mutex::new(None),
      accept_exit: AtomicBool::new(false),
      shutdown_notify: tokio::sync::Notify::new(),
      log,
      rlm_ledger: tokio::sync::Mutex::new(None),
      input_pauses: crate::input_pause_lease::SupervisorPauseTable::default(),
      passive_catalog: std::sync::Mutex::new(None),
      passive_scan_gate: tokio::sync::Mutex::new(()),
      passive_scan_pending: std::sync::atomic::AtomicBool::new(false),
      passive_catalog_epoch: std::sync::atomic::AtomicU64::new(0),
      compaction_journal: std::sync::Mutex::new(compaction_journal),
      interrupted_runs: interrupted_runs::InterruptedRuns::default(),
      chat_memory: std::sync::Mutex::new(None),
      provider_admission,
    })
  }

  /// # Errors
  /// # Panics
  pub async fn run(self: Arc<Self>) -> Result<()> {
    let open_file_limit = eukhe_platform::subprocess::raise_open_file_limit();
    socket::prepare_socket_path(&self.options.socket_path).await?;
    tokio::spawn(signal_drain::install(Arc::clone(&self)));
    let listener =
      eukhe_core::providers::local_transport::endpoint::bind_endpoint(&self.options.socket_path)
        .await
        .with_context(|| {
          format!(
            "bind supervisor socket {}",
            self.options.socket_path.display()
          )
        })?;
    socket::bind_capture_gap().await;
    *self
      .bound_socket_identity
      .lock()
      .unwrap_or_else(PoisonError::into_inner) =
      eukhe_platform::socket_identity(&self.options.socket_path);
    eukhe_platform::subprocess::release_startup_stderr()
      .context("point the daemon's stderr at the null device")?;
    self
      .log
      .append(&format!("supervisor started pid {}", std::process::id()));

    self.boot_adoption.send_replace(false);
    {
      let supervisor = Arc::clone(&self);
      tokio::spawn(async move {
        let settle = SettleBootAdoption(&supervisor.boot_adoption);
        match eukhe_core::session::memory::Memory::open(
          eukhe_core::session::memory::chat_dir(&supervisor.options.agent_dir),
          Arc::new(eukhe_core::session::memory::SettingsSummarizer::new(
            supervisor.options.agent_dir.clone(),
            eukhe_core::session::admission::AdmissionHandle::new(Arc::clone(
              &supervisor.provider_admission,
            )),
          )),
        )
        .await
        {
          Ok(memory) => {
            let owner = if memory.owns().await {
              "owner"
            } else {
              "client"
            };
            supervisor
              .log
              .append(&format!("chat memory open ({owner})"));
            *supervisor
              .chat_memory
              .lock()
              .unwrap_or_else(PoisonError::into_inner) = Some(memory);
          }
          Err(error) => supervisor
            .log
            .append(&format!("chat memory unavailable: {error:#}")),
        }
        (open_file_limit).map_or_else(
          |error| {
            supervisor
              .log
              .append(&format!("open file limit raise failed: {error}"));
          },
          |limit| supervisor.log.append(&format!("open file limit {limit}")),
        );

        boot_reap::reap_predecessors(&supervisor).await;
        let removed =
          socket::reap_stale_worker_sockets_with_report(&supervisor.options.socket_path, |error| {
            supervisor.log_line(&format!(
              "boot reap: failed to read worker socket directory: {error}"
            ));
          })
          .await;
        if removed > 0 {
          supervisor.log_line(&format!(
            "boot reap: removed {removed} stale worker socket(s)"
          ));
        }

        supervisor.adopt_persisted_workers().await;
        drop(settle);
        supervisor.report_dormant_scheduled_jobs().await;
      });
    }

    {
      let supervisor = Arc::clone(&self);
      let mut adopted = self.boot_adoption.subscribe();
      tokio::spawn(async move {
        Supervisor::wait_for_adoption_signal(&mut adopted).await;
        supervisor.spawn_passive_catalog_warmup();
      });
    }

    {
      let supervisor = Arc::clone(&self);
      tokio::spawn(async move {
        crate::workspace::session_archive::archive_sweep_loop(&supervisor).await;
      });
    }

    {
      let supervisor = Arc::clone(&self);
      tokio::task::spawn_blocking(move || {
        let leases = crate::lease::reclaim_dead_owner_leases(&supervisor.options.agent_dir);
        let logs = worker_stderr::prune_socket_logs(
          &supervisor.options.agent_dir,
          &supervisor.options.socket_path,
        );
        if leases + logs > 0 {
          supervisor.log_line(&format!(
            "boot cleanup: removed {leases} dead-owner lease dir(s), {logs} old socket log(s)"
          ));
        }
      });
    }
    accept_loop::serve(&self, listener).await?;
    let expected_identity = self
      .bound_socket_identity
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone();
    socket::cleanup_socket_path_after_close(&self.options.socket_path, expected_identity);
    Ok(())
  }
}

pub(crate) enum Outbound {
  Line(Value),
  Raw(Vec<u8>),
}

struct SettleBootAdoption<'a>(&'a tokio::sync::watch::Sender<bool>);

impl Drop for SettleBootAdoption<'_> {
  fn drop(&mut self) {
    self.0.send_replace(true);
  }
}

/// # Errors
pub async fn run_supervisor(options: SupervisorOptions) -> Result<()> {
  let supervisor = Arc::new(Supervisor::new(options)?);
  supervisor.run().await
}
