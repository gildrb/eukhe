pub const WORKER_RUNTIME_THREADS: usize = 4;
mod config;
pub mod durable_host;
mod env;
mod session_core;

pub(crate) use config::WorkerConfig;
mod agent_reply;
mod budget;
mod checks;
mod effects;
pub(crate) use budget::CreateBudget;
mod input;
pub(crate) use input::{parse_prompt_images, submit_input, InputRequest, InputRowError};
mod harness_end;
mod lifecycle;
mod memory_updates;
mod passivation;
mod pause_workers;
mod run_gate;
mod run_outcome;
pub(crate) use run_gate::RunAdmission;
mod state_tree;
mod summary;
mod title;
mod undo;
pub(crate) use undo::diff_scope;

mod connection;

pub(crate) use connection::{AuthOutcome, ConnectionSink, EventPump, OutboundFrame, OutboundType};

mod create;
mod interrupted_run;

use create::active_session_id_of;
pub(crate) use create::CreateParams;
pub(crate) use summary::{
  emit_action_update_locked, emit_event_locked, emit_worker_event_with, model_identity,
  push_roster_delta, shown_model, RosterPushContext,
};

mod commands;
pub(crate) type CommandResult = Result<Option<Value>>;
pub(crate) use commands::resubmit_suspended;
pub(crate) use commands::{drain_withdrawn, mutate_withdrawn, set_withdrawn, WithdrawnList};

#[cfg(test)]
mod tests;

pub(crate) use durable_host::{HostedSession, SessionSlot};
pub use env::{
  WORKER_ACTIVE_SESSION_ID_ENV, WORKER_CWD_ENV, WORKER_INSTANCE_ID_ENV,
  WORKER_RECOVERY_JOURNAL_ENV, WORKER_ROLE_ENV, WORKER_SCRIPT_ENV, WORKER_SOCKET_ENV,
  WORKER_SUPERVISOR_LOST_EXIT_MS_ENV, WORKER_SUPERVISOR_SOCKET_ENV, WORKER_TOKEN_ENV,
};
use serde_json::Map;
pub(crate) use session_core::{RuntimeKind, SessionCore};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use eukhe_platform::transport::TransportStream;
use serde_json::{json, Value};
use tokio::sync::broadcast;

use crate::journal::WorkerRecoveryJournal;
use crate::paths;
use crate::protocol::{
  create_daemon_event_meta, create_daemon_replay_info, current_protocol_info,
  default_client_capabilities, normalize_client_capabilities, response_failure, response_success,
  DaemonOutbound, DaemonResponse, DaemonResumeCursor, DaemonSessionClosedReason,
  DAEMON_APP_VERSION, DAEMON_SCHEMA_ID, DAEMON_SCHEMA_REVISION,
};
use crate::registration::RegistrationHandle;
use crate::transport::peer::{
  peer_command_allowed, worker_peer_command_allowed, ConnectionRole, PeerGrantStore,
  PEER_COMMAND_NOT_ALLOWED,
};
use eukhe_platform::framing::{write_frame, write_frame_segments};
use eukhe_types::daemon::framing::DEFAULT_PRIVATE_FRAME_LIMITS;

use eukhe_types::daemon::{AgentConnectionState, SessionActionSnapshot};

pub(crate) const SIDE_QUESTION_SETTLE_TIMEOUT: Duration = Duration::from_secs(3);

pub struct Worker {
  pub(crate) config: WorkerConfig,
  pub(crate) bound_socket_identity: std::sync::Mutex<Option<eukhe_types::daemon::SocketIdentity>>,
  pub(crate) listener_close_requested: tokio::sync::Notify,
  pub(crate) listener_closed: tokio::sync::Notify,
  registration: Option<RegistrationHandle>,
  pub(crate) supervisor_claims: std::sync::Arc<std::sync::atomic::AtomicUsize>,
  pub(crate) core: Arc<Mutex<SessionCore>>,
  pub(crate) session: SessionSlot,
  roster_delta_sequence: std::sync::Arc<std::sync::atomic::AtomicU64>,
  pub(crate) session_attachments: std::sync::Mutex<std::collections::HashMap<String, Vec<String>>>,
  pub(crate) released_attach_tokens: std::sync::Mutex<std::collections::HashSet<String>>,
  pub(crate) events: Arc<EventPump>,
  recovery: Arc<Mutex<Option<WorkerRecoveryJournal>>>,
  side_questions: crate::side_question::SideQuestionManager,
  pub(crate) editor_permissions: crate::hosting::editor_permission::EditorPermissions,
  pub(crate) peer_grants: PeerGrantStore,
  pub(crate) supervisor_link: Arc<crate::supervisor_link::SupervisorLink>,
  pub(crate) compaction: crate::compaction::CompactionManager,
  pub(crate) tree_navigation: crate::branch_navigation::TreeNavigation,
  pub(crate) context_tree: std::sync::Arc<crate::workspace::context_tree_cache::ContextTreeCache>,
  exports: crate::session_export::ExportCommands,
  acp_mcp: std::sync::Arc<std::sync::Mutex<eukhe_core::providers::mcp::McpManager>>,
  pub(crate) user_bash: std::sync::Arc<crate::hosting::user_bash::UserBash>,
  pub(crate) roster_pushes: crate::observation::roster_activity::RosterPushQueue,
  pub(crate) agent_messages: crate::agent_message_ingest::AgentMessageIngest,
  pub(crate) input_pauses: crate::session_input_pause::InputPauseTable,
  pub(crate) navigation: crate::session_navigation::SessionNavigation,
  pub(crate) prompt_admissions: crate::prompt_admission::WorkerAdmissions,
  pub(crate) scheduled: std::sync::Arc<crate::scheduling::scheduled_jobs::ScheduledJobs>,
  pub(crate) herdr: std::sync::Arc<std::sync::Mutex<crate::observation::herdr::HerdrReporter>>,
  pub(crate) herdr_generation: std::sync::Arc<std::sync::atomic::AtomicU64>,
  create_gate: tokio::sync::Mutex<()>,
  pub(crate) park_notify: std::sync::Arc<tokio::sync::Notify>,
  pub(crate) replacement_gate: tokio::sync::Mutex<()>,
  pub(crate) rename_gate: tokio::sync::Mutex<()>,
  chat_memory_open: tokio::sync::Mutex<()>,
  memory_updates: std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
  state_tree_updates: std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
  budget_updates: std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
  scripted_models: std::sync::OnceLock<durable_host::ScriptedModels>,
  pub(crate) job_notices: Mutex<Option<crate::job_notices::JobNotices>>,
  agent_replies: Arc<agent_reply::AgentReplies>,
  harness_failure: tokio::sync::watch::Sender<Option<harness_end::HarnessFailureHandoff>>,
  this: std::sync::OnceLock<std::sync::Weak<Worker>>,
  title_started: std::sync::atomic::AtomicBool,
}

pub(crate) fn lock_core(core: &Mutex<SessionCore>) -> std::sync::MutexGuard<'_, SessionCore> {
  core
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Worker {
  pub fn new(config: WorkerConfig, registration: Option<RegistrationHandle>) -> Self {
    let events = Arc::new(EventPump::new());
    let supervisor_claims = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let core = Arc::new(Mutex::new(SessionCore::new(
      config.active_session_id.clone(),
    )));
    let session = SessionSlot::default();
    let recovery = Arc::new(Mutex::new(None));
    let roster_link = std::sync::Arc::new(crate::supervisor_link::SupervisorLink::new(
      config.supervisor_socket_path.clone(),
    ));
    let worker_token = std::env::var(WORKER_TOKEN_ENV).unwrap_or_default();
    let roster_delta_sequence = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let input_pauses = crate::session_input_pause::InputPauseTable::new();
    let herdr_slot = std::sync::Arc::new(std::sync::Mutex::new(
      crate::observation::herdr::HerdrReporter::default(),
    ));
    let herdr_generation = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let prompt_admissions = crate::prompt_admission::WorkerAdmissions::new();
    let user_bash = std::sync::Arc::new(crate::hosting::user_bash::UserBash::new());
    let scheduled = std::sync::Arc::new(crate::scheduling::scheduled_jobs::ScheduledJobs::new(
      Arc::clone(&core),
      session.clone(),
      std::sync::Arc::clone(&user_bash),
      Arc::clone(&events),
    ));
    let roster_pushes =
      crate::observation::roster_activity::RosterPushQueue::spawn(RosterPushContext {
        core: Arc::clone(&core),
        session: session.clone(),
        user_bash: std::sync::Arc::clone(&user_bash),
        roster_link: Arc::clone(&roster_link),
        worker_token: worker_token.clone(),
        worker_instance_id: config.worker_instance_id.clone(),
        roster_delta_sequence: std::sync::Arc::clone(&roster_delta_sequence),
      });
    crate::observation::roster_activity::spawn_roster_activity_watch(
      &events,
      roster_pushes.clone(),
    );
    let park_notify = std::sync::Arc::new(tokio::sync::Notify::new());
    tokio::spawn(passivation::passivation_loop(passivation::ParkContext {
      core: Arc::clone(&core),
      session: session.clone(),
      user_bash: std::sync::Arc::clone(&user_bash),
      input_pauses: input_pauses.clone(),
      scheduled: std::sync::Arc::clone(&scheduled),
      link: Arc::clone(&roster_link),
      worker_token,
      agent_dir: config.agent_dir.clone(),
      park_notify: std::sync::Arc::clone(&park_notify),
    }));
    let side_questions = crate::side_question::SideQuestionManager::new(
      session.clone(),
      events.clone(),
      config.active_session_id.clone(),
    );
    let relay_link = Arc::clone(&roster_link);
    let editor_permissions = crate::hosting::editor_permission::EditorPermissions::new(
      Arc::clone(&core),
      events.clone(),
      config.active_session_id.clone(),
      Arc::new(move |command| {
        let link = Arc::clone(&relay_link);
        Box::pin(async move {
          link
            .request(
              command,
              std::time::Duration::from_millis(crate::supervisor::WORKER_REQUEST_TIMEOUT_MS),
            )
            .await
        })
      }),
    );
    let compaction =
      crate::compaction::CompactionManager::new(session.clone(), events.clone(), Arc::clone(&core));
    let tree_navigation = crate::branch_navigation::TreeNavigation::new(session.clone());
    let exports = crate::session_export::ExportCommands::new(session.clone());
    let agent_dir = config.agent_dir.clone();
    let acp_mcp =
      eukhe_core::providers::mcp::McpManager::new(eukhe_core::providers::mcp::McpManagerOptions {
        auth_storage: eukhe_core::providers::auth::AuthStorage::create(&agent_dir),
        get_user_servers: Box::new(|| None),
        agent_dir: Some(agent_dir),
        get_catalog_sources: None,
        probe_override: None,
      });
    let navigation =
      crate::session_navigation::SessionNavigation::new(session.clone(), Arc::clone(&core));
    Worker {
      config,
      bound_socket_identity: std::sync::Mutex::new(None),
      listener_close_requested: tokio::sync::Notify::new(),
      listener_closed: tokio::sync::Notify::new(),
      registration,
      supervisor_claims,
      core,
      session,
      roster_delta_sequence,
      session_attachments: std::sync::Mutex::new(std::collections::HashMap::new()),
      released_attach_tokens: std::sync::Mutex::new(std::collections::HashSet::new()),
      events,
      recovery,
      side_questions,
      editor_permissions,
      peer_grants: PeerGrantStore::new(),
      supervisor_link: roster_link,
      compaction,
      tree_navigation,
      context_tree: std::sync::Arc::new(
        crate::workspace::context_tree_cache::ContextTreeCache::new(),
      ),
      exports,
      acp_mcp: std::sync::Arc::new(std::sync::Mutex::new(acp_mcp)),
      user_bash,
      roster_pushes,
      agent_messages: crate::agent_message_ingest::AgentMessageIngest::new(),
      input_pauses,
      navigation,
      prompt_admissions,
      scheduled,
      herdr: herdr_slot,
      herdr_generation,
      create_gate: tokio::sync::Mutex::new(()),
      park_notify,
      replacement_gate: tokio::sync::Mutex::new(()),
      rename_gate: tokio::sync::Mutex::new(()),
      chat_memory_open: tokio::sync::Mutex::new(()),
      memory_updates: std::sync::Mutex::new(None),
      state_tree_updates: std::sync::Mutex::new(None),
      budget_updates: std::sync::Mutex::new(None),
      scripted_models: std::sync::OnceLock::new(),
      job_notices: Mutex::new(None),
      agent_replies: Arc::new(agent_reply::AgentReplies::new(
        std::env::var_os(WORKER_SUPERVISOR_SOCKET_ENV).map_or_default(std::path::PathBuf::from),
      )),
      harness_failure: tokio::sync::watch::Sender::new(None),
      this: std::sync::OnceLock::new(),
      title_started: std::sync::atomic::AtomicBool::new(false),
    }
  }

  pub(crate) fn bridge_sink(&self) -> durable_host::bridge::BridgeSink {
    let core = Arc::clone(&self.core);
    let recovery = Arc::clone(&self.recovery);
    let roster_pushes = self.roster_pushes.clone();
    let herdr = std::sync::Arc::clone(&self.herdr);
    let park_notify = std::sync::Arc::clone(&self.park_notify);
    let agent_replies = Arc::clone(&self.agent_replies);
    let (shape_pushes, shape_park) = (
      self.roster_pushes.clone(),
      std::sync::Arc::clone(&self.park_notify),
    );
    durable_host::bridge::BridgeSink {
      core: Arc::clone(&self.core),
      events: Arc::clone(&self.events),
      on_shape: Arc::new(move || {
        shape_pushes.push();
        shape_park.notify_one();
      }),
      on_run: Arc::new(move |change| {
        use durable_host::bridge::RunChange;
        let error_hold = match change {
          RunChange::RetryStarted => {
            herdr
              .lock()
              .unwrap_or_else(std::sync::PoisonError::into_inner)
              .retry_started();
            return;
          }
          RunChange::Started => None,
          RunChange::Ended { error_hold } => Some(error_hold),
        };
        let busy = error_hold.is_none();
        let more_queued = {
          let mut core = lock_core(&core);
          if !busy {
            core.last_activity_ms = crate::util::now_ms();
          }
          core
            .view
            .as_ref()
            .is_some_and(|view| !view.inbox.is_empty())
        };
        if let Err(error) = record_recovery_with(
          &recovery,
          &core,
          busy,
          if busy { "run_started" } else { "run_ended" },
        ) {
          tracing::error!(%error, "worker run recovery record failed");
        }
        let reporter = herdr
          .lock()
          .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(error_hold) = error_hold {
          reporter.run_ended(error_hold, more_queued);
        } else {
          reporter.run_started();
        }
        drop(reporter);
        if !busy {
          park_notify.notify_one();
          let (replies, core) = (Arc::clone(&agent_replies), Arc::clone(&core));
          tokio::spawn(async move { replies.deliver_latest(&core).await });
        }
        roster_pushes.push();
      }),
    }
  }

  /// # Errors
  pub(crate) async fn show_conversation(
    &self,
    hosted: &HostedSession,
    conversation: &eukhe_durable::harness::Conversation,
  ) -> eukhe_durable::session::SessionResult<()> {
    hosted.show(conversation, self.bridge_sink()).await
  }

  pub(crate) fn herdr_session_ref(
    core: &SessionCore,
  ) -> crate::observation::herdr::HerdrSessionRef {
    crate::observation::herdr::HerdrSessionRef::new(
      core.session_file(),
      (!core.session_id.is_empty()).then(|| core.session_id.clone()),
    )
  }

  pub(crate) async fn close_listener_then_cleanup_socket(&self) {
    self.listener_close_requested.notify_one();
    self.listener_closed.notified().await;
    let expected_identity = self.bound_socket_identity.lock().unwrap().clone();
    crate::socket::cleanup_socket_path_after_close(&self.config.socket_path, expected_identity);
  }

  pub(crate) async fn finish_close(&self) -> Result<()> {
    self
      .record_recovery(false, "shutdown")
      .context("record shutdown recovery")?;
    self.close_listener_then_cleanup_socket().await;
    Ok(())
  }

  pub(crate) async fn exit_refused_registration(&self) {
    eprintln!(
            "eukhe-daemon worker {}: registration refused (the supervisor no longer owns this identity); retiring",
            std::process::id()
        );
    if let Err(error) = self.handle_shutdown().await {
      tracing::error!(
          error = %format_args!("{error:#}"),
          "refused-registration shutdown failed; refusing to exit without durable evidence"
      );
      return;
    }
    if let Err(error) = self.finish_close().await {
      tracing::error!(%error, "refused-registration close failed; refusing to exit without durable evidence");
      return;
    }
    std::process::exit(0)
  }
}

/// # Errors
pub(crate) fn record_recovery_with(
  recovery: &Arc<Mutex<Option<WorkerRecoveryJournal>>>,
  core: &Arc<Mutex<SessionCore>>,
  busy: bool,
  operation: &str,
) -> Result<()> {
  let mut guard = recovery
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  let Some(journal) = guard.as_mut() else {
    return Ok(());
  };
  let (active_session_id, session_id, session_file) = {
    let core = lock_core(core);
    (
      core.active_session_id.clone(),
      core.session_id.clone(),
      core.session_file(),
    )
  };
  journal
    .record(
      &active_session_id,
      &session_id,
      session_file.as_deref(),
      busy,
      operation,
    )
    .with_context(|| format!("record recovery operation {operation}"))
}

pub(crate) fn start_busy_refresh(worker: &Arc<Worker>) {
  let worker = Arc::downgrade(worker);
  tokio::spawn(async move {
    let period = Duration::from_millis(crate::timeouts::BUSY_REFRESH_MS);
    let mut ticks = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
      ticks.tick().await;
      let Some(worker) = worker.upgrade() else {
        return;
      };
      match worker.session_work().await {
        crate::hosting::work_gate::Work::Idle => {}
        crate::hosting::work_gate::Work::Ongoing => {
          if let Err(error) = refresh_busy_tick(&worker.recovery, &worker.core) {
            tracing::error!(
                %error,
                "worker busy evidence refresh failed; stopping busy refresh"
            );
            return;
          }
        }
      }
    }
  });
}

/// # Errors
pub(crate) fn refresh_busy_tick(
  recovery: &Arc<Mutex<Option<WorkerRecoveryJournal>>>,
  core: &Arc<Mutex<SessionCore>>,
) -> Result<()> {
  let (active_session_id, session_id, session_file) = {
    let core = lock_core(core);
    (
      core.active_session_id.clone(),
      core.session_id.clone(),
      core.session_file(),
    )
  };
  let mut guard = recovery
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  let Some(journal) = guard.as_mut() else {
    return Ok(());
  };
  journal
    .refresh_session_busy(&active_session_id, &session_id, session_file.as_deref())
    .context("refresh session busy evidence")
}

/// # Errors
pub async fn run_worker() -> Result<()> {
  if std::env::var(WORKER_ROLE_ENV).unwrap_or_default() != "1" {
    return Err(anyhow!("worker mode requires {WORKER_ROLE_ENV}=1"));
  }
  let config = WorkerConfig::from_env()?;
  if let Err(error) = eukhe_platform::group_journal::open(&crate::journal::group_journal_path(
    &config.recovery_journal_path,
  )) {
    eprintln!(
      "eukhe-daemon worker {}: the process group journal did not open: {error}",
      std::process::id()
    );
  }
  let registration = crate::registration::start(&config);
  let worker = Arc::new(Worker::new(config, registration));
  let _ = worker.this.set(Arc::downgrade(&worker));
  if let Some(handle) = worker.registration.clone() {
    let worker = Arc::clone(&worker);
    tokio::spawn(async move {
      handle.retired().await;
      worker.exit_refused_registration().await;
    });
  }
  let failed = async {
    let failure = worker.try_retire_failed_harness().await?;
    worker.close_listener_then_cleanup_socket().await;
    Ok::<_, anyhow::Error>(failure)
  };
  tokio::select! {
      served = Arc::clone(&worker).serve() => served,
      failure = failed => match failure {
          Ok(failure) => {
              eprintln!(
                  "eukhe-daemon worker {}: {failure}; exiting for revival",
                  std::process::id()
              );
              std::process::exit(harness_end::HARNESS_FAILED_EXIT_CODE)
          }
          Err(error) => {
              tracing::error!(
                  %error,
                  "harness failure evidence was not durable; refusing exit without revival evidence"
              );
              std::future::pending::<Result<(), anyhow::Error>>().await
          }
      }
  }
}
