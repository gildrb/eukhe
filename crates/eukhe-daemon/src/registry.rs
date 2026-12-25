use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::Arc;

use anyhow::{anyhow, Result};
use eukhe_types::daemon::DaemonWorkerDescriptor;
use serde_json::Value;
use tokio::sync::{Mutex, OwnedMutexGuard};

use crate::protocol::DaemonResponse;
use crate::supervisor::restart_budget::RestartBudget;

pub(crate) struct WorkerRequest {
  pub(crate) request_id: String,
  pub(crate) command_type: String,
  pub(crate) payload: Value,
}

pub(crate) enum WorkerReply {
  Typed(DaemonResponse),
  Relayed(WorkerRelay),
}

pub(crate) struct WorkerRelay {
  pub(crate) success: Option<bool>,
  pub(crate) active_session_id: Option<String>,
  pub(crate) payload: Vec<u8>,
}

impl WorkerReply {
  pub(crate) fn typed(self) -> anyhow::Result<DaemonResponse> {
    match self {
      WorkerReply::Typed(response) => Ok(response),
      WorkerReply::Relayed(relay) => serde_json::from_slice::<DaemonResponse>(&relay.payload)
        .map_err(|error| anyhow!("invalid worker response: {error}")),
    }
  }
}

/// Command-route liveness for one resident worker, watched by the
/// supervisor's replacement-aware route (`route_command_ready`).
/// `Connected` tracks the live worker socket (both supervisor-side pumps
/// move it to `Disconnected` when the connection dies); `session_ready`
/// marks the worker's session-create boundary (a fresh create and a
/// replacement's create replay; a client command must never overtake
/// it); `Retired` marks a worker that will not come back (restart
/// give-up, intentional stop) so waiting routes fail fast instead of
/// parking on the deadline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum RoutePhase {
  /// No live worker socket.
  #[default]
  Disconnected,
  /// A live worker socket; `session_ready` once its session opens.
  Connected { session_ready: bool },
  /// The worker will not come back.
  Retired,
}

impl RoutePhase {
  /// A live connection begins with the session boundary pending.
  fn connect(self) -> Self {
    match self {
      Self::Disconnected | Self::Retired => Self::Connected {
        session_ready: false,
      },
      Self::Connected { .. } => self,
    }
  }

  /// The connection died: no route until a new connection arrives.
  fn lose(self) -> Self {
    match self {
      Self::Connected { .. } => Self::Disconnected,
      other @ (Self::Disconnected | Self::Retired) => other,
    }
  }

  /// The session-create boundary completed.
  fn ready_session(self) -> Self {
    match self {
      Self::Connected { .. } => Self::Connected {
        session_ready: true,
      },
      other => other,
    }
  }

  /// A replacement's create replay is pending: the boundary reopens.
  fn replay(self) -> Self {
    match self {
      Self::Connected { .. } => Self::Connected {
        session_ready: false,
      },
      other => other,
    }
  }

  /// The worker will not come back.
  fn retired() -> Self {
    Self::Retired
  }

  pub(crate) fn is_connected(self) -> bool {
    match self {
      Self::Connected { .. } => true,
      Self::Disconnected | Self::Retired => false,
    }
  }

  pub(crate) fn is_ready(self) -> bool {
    match self {
      Self::Connected { session_ready } => session_ready,
      Self::Disconnected | Self::Retired => false,
    }
  }

  pub(crate) fn is_retired(self) -> bool {
    match self {
      Self::Retired => true,
      Self::Disconnected | Self::Connected { .. } => false,
    }
  }
}

pub(crate) struct ResidentWorker {
  pub(crate) worker_id: String,
  pub(crate) descriptor: Mutex<DaemonWorkerDescriptor>,
  pub(crate) descriptor_path: PathBuf,
  pub(crate) cmd_tx: Mutex<Option<tokio::sync::mpsc::Sender<WorkerRequest>>>,
  pub(crate) inflight: Arc<tokio::sync::Semaphore>,
  pub(crate) pending: Mutex<HashMap<String, tokio::sync::oneshot::Sender<WorkerReply>>>,
  pub(crate) intentional_stop: AtomicBool,
  pub(crate) restart_budget: Mutex<RestartBudget>,
  pub(crate) survivor: Mutex<Option<(u32, Option<String>)>>,
  pub(crate) peer_transport_capable: AtomicBool,
  pub(crate) heartbeat_snapshot: Mutex<Option<WorkerHeartbeatSnapshot>>,
  pub(crate) cron_snapshot: Mutex<Option<WorkerCronSnapshot>>,
  pub(crate) cron_snapshot_generation: AtomicU64,
  pub(crate) heartbeat_snapshot_generation: AtomicU64,
  /// Route liveness, published to waiters through a watch channel (the
  /// replacement-aware route clones a receiver and sleeps until the
  /// worker is route-ready or retired).
  route_state_tx: tokio::sync::watch::Sender<RoutePhase>,
  /// The root-identity transition's persist is unresolved (the
  /// descriptor moved but the durable record write failed): the next
  /// roster write re-runs the transition's persist from the live state
  /// before a restart can replay the superseded session.
  identity_persist_pending: AtomicBool,
  identity_quarantined: AtomicBool,
  connection_epoch: AtomicU64,
  pub(crate) compaction: crate::compaction_supervision::CompactionSupervision,
  pub(crate) owner_cleanup: std::sync::Mutex<Option<tokio::task::AbortHandle>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkerHeartbeatSnapshot {
  pub(crate) rows: Vec<Value>,
  pub(crate) generation: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WorkerCronSnapshot {
  pub(crate) jobs: Vec<eukhe_core::cron::AgentCronJob>,
  pub(crate) generation: u64,
}

impl ResidentWorker {
  pub(crate) fn new(
    worker_id: String,
    descriptor: DaemonWorkerDescriptor,
    descriptor_path: PathBuf,
  ) -> Arc<Self> {
    let (route_state_tx, _) = tokio::sync::watch::channel(RoutePhase::Disconnected);
    Arc::new(ResidentWorker {
      worker_id,
      descriptor: Mutex::new(descriptor),
      descriptor_path,
      cmd_tx: Mutex::new(None),
      inflight: Arc::new(tokio::sync::Semaphore::new(
        crate::backpressure::WORKER_INFLIGHT_CAPACITY,
      )),
      pending: Mutex::new(HashMap::new()),
      intentional_stop: AtomicBool::new(false),
      restart_budget: Mutex::new(RestartBudget::default()),
      survivor: Mutex::new(None),
      peer_transport_capable: AtomicBool::new(false),
      heartbeat_snapshot: Mutex::new(None),
      cron_snapshot: Mutex::new(None),
      heartbeat_snapshot_generation: AtomicU64::new(0),
      cron_snapshot_generation: AtomicU64::new(0),
      route_state_tx,
      identity_persist_pending: AtomicBool::new(false),
      identity_quarantined: AtomicBool::new(false),
      connection_epoch: AtomicU64::new(0),
      compaction: crate::compaction_supervision::CompactionSupervision::default(),
      owner_cleanup: std::sync::Mutex::new(None),
    })
  }

  pub(crate) fn route_state(&self) -> RoutePhase {
    *self.route_state_tx.borrow()
  }

  /// A receiver that follows every route-state transition (the
  /// replacement-aware route waits on it).
  pub(crate) fn route_state_watcher(&self) -> tokio::sync::watch::Receiver<RoutePhase> {
    self.route_state_tx.subscribe()
  }

  fn transition_route_state(&self, apply: impl FnOnce(RoutePhase) -> RoutePhase) {
    self.route_state_tx.send_if_modified(|state| {
      let next = apply(*state);
      if next == *state {
        false
      } else {
        *state = next;
        true
      }
    });
  }

  pub(crate) fn note_connection_live(&self) -> u64 {
    let epoch = self
      .connection_epoch
      .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
      + 1;
    self.transition_route_state(RoutePhase::connect);
    epoch
  }

  pub(crate) fn connection_is_current(&self, epoch: u64) -> bool {
    epoch
      == self
        .connection_epoch
        .load(std::sync::atomic::Ordering::SeqCst)
  }

  pub(crate) async fn install_command_channel(
    &self,
    epoch: u64,
    cmd_tx: tokio::sync::mpsc::Sender<WorkerRequest>,
  ) {
    let mut guard = self.cmd_tx.lock().await;
    if !self.connection_is_current(epoch) {
      return;
    }
    *guard = Some(cmd_tx);
  }

  pub(crate) fn note_connection_lost(&self, epoch: u64) {
    if epoch
      != self
        .connection_epoch
        .load(std::sync::atomic::Ordering::SeqCst)
    {
      return;
    }
    self.transition_route_state(RoutePhase::lose);
  }

  pub(crate) fn note_session_ready(&self) {
    self.transition_route_state(RoutePhase::ready_session);
  }

  pub(crate) fn note_session_replaying(&self) {
    self.transition_route_state(RoutePhase::replay);
  }

  pub(crate) fn note_retired(&self) {
    self.transition_route_state(|_phase| RoutePhase::retired());
  }

  pub(crate) fn identity_persist_pending(&self) -> bool {
    self
      .identity_persist_pending
      .load(std::sync::atomic::Ordering::SeqCst)
  }

  pub(crate) fn mark_identity_persist_pending(&self) {
    self
      .identity_persist_pending
      .store(true, std::sync::atomic::Ordering::SeqCst);
  }

  pub(crate) fn clear_identity_persist_pending(&self) {
    self
      .identity_persist_pending
      .store(false, std::sync::atomic::Ordering::SeqCst);
  }

  pub(crate) fn mark_identity_quarantined(&self) {
    self
      .identity_quarantined
      .store(true, std::sync::atomic::Ordering::SeqCst);
  }

  pub(crate) fn clear_identity_quarantine(&self) {
    self
      .identity_quarantined
      .store(false, std::sync::atomic::Ordering::SeqCst);
  }

  pub(crate) fn identity_quarantined(&self) -> bool {
    self
      .identity_quarantined
      .load(std::sync::atomic::Ordering::SeqCst)
  }

  pub(crate) async fn labels(&self) -> (String, String, String) {
    let descriptor = self.descriptor.lock().await;
    let session_file = descriptor.session_file.as_deref().unwrap_or_default();
    let file_stem = std::path::Path::new(session_file)
      .file_stem()
      .map_or_default(|stem| stem.to_string_lossy().to_string());
    let name = descriptor
      .create_command
      .rest
      .get("name")
      .and_then(Value::as_str)
      .unwrap_or_default()
      .to_string();
    (descriptor.root_active_session_id.clone(), file_stem, name)
  }

  pub(crate) async fn store_heartbeat_snapshot(&self, rows: Vec<Value>, generation: u64) {
    let mut snapshot = self.heartbeat_snapshot.lock().await;
    if snapshot
      .as_ref()
      .is_none_or(|stored| generation >= stored.generation)
    {
      *snapshot = Some(WorkerHeartbeatSnapshot { rows, generation });
    }
  }

  pub(crate) async fn store_cron_snapshot(
    &self,
    jobs: Vec<eukhe_core::cron::AgentCronJob>,
    generation: u64,
  ) {
    let mut snapshot = self.cron_snapshot.lock().await;
    if snapshot
      .as_ref()
      .is_none_or(|stored| generation >= stored.generation)
    {
      *snapshot = Some(WorkerCronSnapshot { jobs, generation });
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkerRegistration {
  pub(crate) active_session_id: String,
  pub(crate) session_id: Option<String>,
  pub(crate) socket_path: String,
  pub(crate) worker_instance_id: Option<String>,
  pub(crate) pid: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RegistrationRecord {
  pub(crate) registration: WorkerRegistration,
  pub(crate) registered_at: String,
  pub(crate) epoch: u64,
}

type AdoptionLock = Mutex<()>;

pub(crate) struct SessionRegistry {
  workers: Mutex<HashMap<String, Arc<ResidentWorker>>>,
  registrations: Mutex<HashMap<String, RegistrationRecord>>,
  adoption_locks: Mutex<HashMap<String, Arc<AdoptionLock>>>,
}

pub(crate) fn canonical_session_file_string(session_file: &str) -> String {
  std::path::Path::new(session_file)
    .canonicalize()
    .map_or_else(
      |_| session_file.to_string(),
      |path| path.to_string_lossy().to_string(),
    )
}

impl SessionRegistry {
  pub(crate) fn new() -> Self {
    SessionRegistry {
      workers: Mutex::new(HashMap::new()),
      registrations: Mutex::new(HashMap::new()),
      adoption_locks: Mutex::new(HashMap::new()),
    }
  }

  pub(crate) async fn insert(&self, resident: Arc<ResidentWorker>) {
    self
      .workers
      .lock()
      .await
      .insert(resident.worker_id.clone(), resident);
  }

  pub(crate) async fn remove(&self, worker_id: &str) -> Option<Arc<ResidentWorker>> {
    self.workers.lock().await.remove(worker_id)
  }

  pub(crate) async fn clear(&self) {
    self.workers.lock().await.clear();
  }

  pub(crate) async fn forget(&self, worker_id: &str) {
    self.registrations.lock().await.remove(worker_id);
    self.adoption_locks.lock().await.remove(worker_id);
  }

  pub(crate) async fn get(&self, worker_id: &str) -> Option<Arc<ResidentWorker>> {
    self.workers.lock().await.get(worker_id).cloned()
  }

  pub(crate) async fn list(&self) -> Vec<Arc<ResidentWorker>> {
    self.workers.lock().await.values().cloned().collect()
  }

  pub(crate) async fn find_by_session_file(
    &self,
    session_file: &str,
  ) -> Option<Arc<ResidentWorker>> {
    self
      .list_by_session_file(session_file)
      .await
      .into_iter()
      .next()
  }

  pub(crate) async fn session_files(&self) -> Vec<String> {
    let mut files = Vec::new();
    for resident in self.list().await {
      if resident.identity_quarantined() {
        continue;
      }
      let owned = resident
        .descriptor
        .lock()
        .await
        .session_file
        .clone()
        .unwrap_or_default();
      if !owned.is_empty() {
        files.push(owned);
      }
    }
    files
  }

  pub(crate) async fn owns_session_file_path(
    &self,
    session_file: &str,
    canonical_file: &str,
  ) -> bool {
    for resident in self.list().await {
      if resident.identity_quarantined() {
        continue;
      }
      let descriptor = resident.descriptor.lock().await;
      if descriptor
        .session_file
        .as_deref()
        .is_some_and(|owned| owned == session_file || owned == canonical_file)
      {
        return true;
      }
    }
    false
  }

  pub(crate) async fn list_by_session_file(&self, session_file: &str) -> Vec<Arc<ResidentWorker>> {
    let target = canonical_session_file_string(session_file);
    let mut matches = Vec::new();
    for resident in self.list().await {
      if resident.identity_quarantined() {
        continue;
      }
      let owned = resident
        .descriptor
        .lock()
        .await
        .session_file
        .clone()
        .unwrap_or_default();
      if canonical_session_file_string(&owned) == target {
        matches.push(resident);
      }
    }
    matches
  }

  pub(crate) async fn find_by_token(&self, token: &str) -> Option<Arc<ResidentWorker>> {
    for resident in self.list().await {
      if resident.descriptor.lock().await.authentication_token == token {
        return Some(resident);
      }
    }
    None
  }

  pub(crate) async fn record_registration(
    &self,
    registration: WorkerRegistration,
  ) -> RegistrationRecord {
    let mut registrations = self.registrations.lock().await;
    let epoch = registrations
      .get(&registration.active_session_id)
      .map_or(1, |record| record.epoch + 1);
    let record = RegistrationRecord {
      registration,
      registered_at: crate::util::now_iso(),
      epoch,
    };
    registrations.insert(
      record.registration.active_session_id.clone(),
      record.clone(),
    );
    record
  }

  pub(crate) async fn resolve(&self, selector: &str) -> Result<Arc<ResidentWorker>> {
    if let Some(resident) = self.get(selector).await {
      if !resident.identity_quarantined() {
        return Ok(resident);
      }
    }
    let mut matches: Vec<(Arc<ResidentWorker>, String, String)> = Vec::new();
    for resident in self.list().await {
      if resident.identity_quarantined() {
        continue;
      }
      let (root_id, file_stem, name) = resident.labels().await;
      if selector_matches(&root_id, selector)
        || selector_matches(&file_stem, selector)
        || (!name.is_empty() && name == selector)
      {
        matches.push((resident, root_id, name));
      }
    }
    if matches.len() == 1 {
      return Ok(matches.pop().map(|(r, ..)| r).expect("one match"));
    }
    if matches.len() > 1 {
      let rendered = matches
        .iter()
        .map(|(_, root, name)| {
          if name.is_empty() {
            root.clone()
          } else {
            format!("{root} ({name})")
          }
        })
        .collect::<Vec<_>>()
        .join(", ");
      return Err(anyhow!(
        "Ambiguous active session \"{selector}\": matches {rendered}"
      ));
    }
    Err(anyhow!("Unknown active session: {selector}"))
  }

  pub(crate) async fn adoption_guard(&self, worker_id: &str) -> OwnedMutexGuard<()> {
    let lock = {
      let mut locks = self.adoption_locks.lock().await;
      Arc::clone(locks.entry(worker_id.to_string()).or_default())
    };
    lock.lock_owned().await
  }
}

pub(crate) fn selector_matches(candidate: &str, suffix: &str) -> bool {
  let normalize = |value: &str| -> String { value.replace('-', "").to_lowercase() };
  let candidate = normalize(candidate);
  let suffix = normalize(suffix);
  !suffix.is_empty() && candidate.ends_with(&suffix)
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
