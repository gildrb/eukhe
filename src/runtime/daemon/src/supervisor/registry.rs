mod clients;

#[cfg(test)]
pub(crate) use clients::OWNED_WORKER_DISCONNECT_GRACE;

use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum RoutePhase {
  #[default]
  Disconnected,
  Connected {
    session_ready: bool,
  },
  Retired,
}

impl RoutePhase {
  fn connect(self) -> Self {
    match self {
      Self::Disconnected | Self::Retired => Self::Connected {
        session_ready: false,
      },
      Self::Connected { .. } => self,
    }
  }

  fn lose(self) -> Self {
    match self {
      Self::Connected { .. } => Self::Disconnected,
      other @ (Self::Disconnected | Self::Retired) => other,
    }
  }

  fn ready_session(self) -> Self {
    match self {
      Self::Connected { .. } => Self::Connected {
        session_ready: true,
      },
      other => other,
    }
  }

  fn replay(self) -> Self {
    match self {
      Self::Connected { .. } => Self::Connected {
        session_ready: false,
      },
      other => other,
    }
  }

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
  session_path: std::sync::Mutex<Option<SessionPath>>,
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
  route_state_tx: tokio::sync::watch::Sender<RoutePhase>,
  identity_persist_pending: AtomicBool,
  identity_quarantined: AtomicBool,
  connection_epoch: AtomicU64,
  pub(crate) compaction: crate::supervisor::compaction_supervision::CompactionSupervision,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkerHeartbeatSnapshot {
  pub(crate) rows: Vec<Value>,
  pub(crate) generation: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WorkerCronSnapshot {
  pub(crate) jobs: Vec<eukhe_core::orchestration::cron::AgentCronJob>,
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
      session_path: std::sync::Mutex::new(
        descriptor
          .session_file
          .as_deref()
          .and_then(SessionPath::capture),
      ),
      descriptor: Mutex::new(descriptor),
      descriptor_path,
      cmd_tx: Mutex::new(None),
      inflight: Arc::new(tokio::sync::Semaphore::new(
        crate::transport::backpressure::WORKER_INFLIGHT_CAPACITY,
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
      compaction: crate::supervisor::compaction_supervision::CompactionSupervision::default(),
    })
  }

  async fn matches_session_file(&self, target: &str) -> bool {
    let descriptor = self.descriptor.lock().await;
    let Some(file) = descriptor.session_file.as_deref() else {
      return target.is_empty();
    };
    let mut cached = self
      .session_path
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(path) = cached.as_ref() {
      if path.file == file && SessionPath::identity(file) == Some(path.identity) {
        return path.canonical == target;
      }
    }
    *cached = SessionPath::capture(file);
    cached.as_ref().map_or_else(
      || canonical_session_file_string(file) == target,
      |path| path.canonical == target,
    )
  }

  pub(crate) fn route_state(&self) -> RoutePhase {
    *self.route_state_tx.borrow()
  }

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
    jobs: Vec<eukhe_core::orchestration::cron::AgentCronJob>,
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
  clients: std::sync::Mutex<clients::ClientOwnership>,
  registrations: Mutex<HashMap<String, RegistrationRecord>>,
  adoption_locks: Mutex<HashMap<String, Arc<AdoptionLock>>>,
}

#[derive(PartialEq, Eq, Clone, Copy)]
struct SessionPathIdentity {
  dev: u64,
  ino: u64,
  changed: (i64, i64),
}

struct SessionPath {
  file: String,
  canonical: String,
  identity: SessionPathIdentity,
}

impl SessionPath {
  fn identity(file: &str) -> Option<SessionPathIdentity> {
    let metadata = std::fs::metadata(file).ok()?;
    Some(SessionPathIdentity {
      dev: metadata.dev(),
      ino: metadata.ino(),
      changed: (metadata.ctime(), metadata.ctime_nsec()),
    })
  }

  fn capture(file: &str) -> Option<Self> {
    let identity = Self::identity(file)?;
    let canonical = std::fs::canonicalize(file).ok()?;
    Some(Self {
      file: file.to_owned(),
      canonical: canonical.to_string_lossy().into_owned(),
      identity,
    })
  }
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
      clients: std::sync::Mutex::default(),
      registrations: Mutex::new(HashMap::new()),
      adoption_locks: Mutex::new(HashMap::new()),
    }
  }

  #[cfg(test)]
  pub(crate) async fn insert(&self, resident: Arc<ResidentWorker>) {
    self
      .workers
      .lock()
      .await
      .insert(resident.worker_id.clone(), resident);
  }

  pub(crate) async fn remove(&self, worker_id: &str) -> Option<Arc<ResidentWorker>> {
    let mut workers = self.workers.lock().await;
    self.clients().remove(worker_id);
    workers.remove(worker_id)
  }

  pub(crate) async fn clear(&self) {
    let mut workers = self.workers.lock().await;
    self.clients().clear();
    workers.clear();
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
      if resident.matches_session_file(&target).await {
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

  pub(crate) async fn adoption_guard(&self, worker_id: &str) -> OwnedMutexGuard<()> {
    let lock = {
      let mut locks = self.adoption_locks.lock().await;
      Arc::clone(locks.entry(worker_id.to_string()).or_default())
    };
    lock.lock_owned().await
  }
}

impl crate::supervisor::Supervisor {
  pub(crate) async fn resolve_session(&self, selector: &str) -> Result<Arc<ResidentWorker>> {
    if let Some(resident) = self.registry.get(selector).await {
      if !resident.identity_quarantined() {
        return Ok(resident);
      }
    }
    let mut matches = Vec::new();
    for resident in self.registry.list().await {
      if resident.identity_quarantined() {
        continue;
      }
      let descriptor = resident.descriptor.lock().await;
      let root = &descriptor.root_active_session_id;
      let file_stem = descriptor
        .session_file
        .as_deref()
        .and_then(|path| std::path::Path::new(path).file_stem())
        .and_then(std::ffi::OsStr::to_str);
      let address_match = selector_matches(root, selector)
        || file_stem.is_some_and(|stem| selector_matches(stem, selector));
      let roster = self
        .roster
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
      let name = match roster.by_active_session_id(&resident.worker_id) {
        Some(entry) => entry.summary.get("sessionName"),
        None if descriptor.root_session_id.is_none() => descriptor.create_command.rest.get("name"),
        None => None,
      }
      .and_then(Value::as_str)
      .filter(|name| !name.is_empty());
      if address_match || name == Some(selector) {
        let label = name.map_or_else(|| root.clone(), |name| format!("{root} ({name})"));
        drop(roster);
        drop(descriptor);
        matches.push((resident, label));
      }
    }
    if matches.len() > 1 {
      let rendered = matches
        .into_iter()
        .map(|(_, label)| label)
        .collect::<Vec<_>>()
        .join(", ");
      return Err(anyhow!(
        "Ambiguous active session \"{selector}\": matches {rendered}"
      ));
    }
    matches
      .pop()
      .map(|(resident, _)| resident)
      .ok_or_else(|| anyhow!("Unknown active session: {selector}"))
  }
}

pub(crate) fn selector_matches(candidate: &str, suffix: &str) -> bool {
  let normalize = |value: &str| -> String { value.replace('-', "").to_lowercase() };
  let candidate = normalize(candidate);
  let suffix = normalize(suffix);
  !suffix.is_empty() && candidate.ends_with(&suffix)
}

#[cfg(test)]
mod tests;
