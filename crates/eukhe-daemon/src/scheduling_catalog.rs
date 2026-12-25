use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use serde_json::{json, Map, Value};

use eukhe_core::cron::store::{
  read_scheduled_jobs_artifact, AgentCronJobStore, HeartbeatManagementAction,
};
use eukhe_core::cron::{is_heartbeat_cron_job, AgentCronJob};
use eukhe_types::daemon::DaemonCommand;

use crate::protocol::{local_reply, response_failure, response_success, DaemonResponse};
use crate::registry::{canonical_session_file_string, ResidentWorker};
use crate::scheduled_jobs::{job_is_live, job_wire, session_artifact_dir, wire_heartbeat_action};
use crate::session_store::read_session_info;
use crate::supervisor::Supervisor;

/// The catalog merge forwards (TS `forwardToWorker(worker, command, 5000)`).
const CATALOG_FORWARD_TIMEOUT_MS: u64 = 5000;

/// Why a scheduled add did not promote the owned worker.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PromoteError {
  /// The cleared ownership did not persist.
  #[error("{source}")]
  Persist {
    #[source]
    source: anyhow::Error,
  },
  /// Another client owns the session.
  #[error("Session is not owned by this client")]
  NotOwner,
}

/// One passive scheduled job: a job in the session-artifacts tree whose
/// session has no live worker (TS `{ rootSessionFile, job, info }`; the
/// root-session walk feeds the TS wake timers, which this port keeps out
/// of the protocol arms).
#[derive(Clone)]
pub(crate) struct PassiveJob {
  pub(crate) job: AgentCronJob,
  pub(crate) info: crate::session_store::SessionInfo,
  canonical_session_file: String,
}

/// The supervisor-side passive scheduled-jobs snapshot the catalog READ
/// paths serve (TS #2487 `passiveScheduledJobs`): the artifacts-tree scan
/// runs once per generation instead of once per request, so N concurrent
/// catalog requests share one scan instead of enqueuing N. Daemon-owned
/// mutations drop it; a served snapshot older than
/// [`PASSIVE_CATALOG_REFRESH_MS`] re-scans in the background
/// (stale-while-revalidate: requests that arrive during the refresh keep
/// answering from bounded-stale rows).
pub(crate) struct PassiveCatalogSnapshot {
  /// Every passive job the scan saw, before the active-status filter:
  /// `include_inactive` callers filter per read, so one snapshot serves
  /// both catalog spellings.
  pub(crate) rows: Vec<PassiveJob>,
  /// When the scan completed.
  pub(crate) scanned_at: std::time::Instant,
}

/// How long a served passive snapshot may stay served before a background
/// refresh re-scans (TS `PASSIVE_SCHEDULED_JOBS_REFRESH_MS`).
const PASSIVE_CATALOG_REFRESH_MS: u64 = 5_000;

impl PassiveCatalogSnapshot {
  fn is_fresh(&self) -> bool {
    self.scanned_at.elapsed() < std::time::Duration::from_millis(PASSIVE_CATALOG_REFRESH_MS)
  }
}

/// The default listing and passive management cut, before deduplication.
fn listed_job(job: &AgentCronJob, include_inactive: bool) -> bool {
  include_inactive || job_is_live(job)
}

/// A worker's unfiltered catalog serves both listing and owner search.
fn unfiltered_cron_list() -> DaemonCommand {
  DaemonCommand::CronList {
    id: None,
    active_session_id: None,
    include_inactive: Some(true),
    rest: Map::default(),
  }
}

/// Successful replies without a rows array are good empty snapshots.
/// Consume the response so the worker's entire JSON tree need not be cloned.
fn catalog_rows(mut data: Option<Value>, field: &str) -> Vec<Value> {
  let rows = data
    .as_mut()
    .and_then(Value::as_object_mut)
    .and_then(|object| object.remove(field));
  let Some(Value::Array(rows)) = rows else {
    return Vec::new();
  };
  rows
}

async fn current_heartbeats(resident: &ResidentWorker) -> Option<Vec<Value>> {
  let snapshot = resident.heartbeat_snapshot.lock().await;
  snapshot
    .as_ref()
    .filter(|snapshot| {
      snapshot.generation
        == resident
          .heartbeat_snapshot_generation
          .load(Ordering::Relaxed)
    })
    .map(|snapshot| snapshot.rows.clone())
}

fn catalog_failure(command_id: &str, type_name: &str, error: &str) -> (Vec<Value>, bool) {
  local_reply(&response_failure(Some(command_id), type_name, error, None))
}

fn catalog_success(command_id: &str, type_name: &str, data: Value) -> (Vec<Value>, bool) {
  local_reply(&response_success(Some(command_id), type_name, Some(data)))
}

/// TS `sortCronJobs`: by next run time, jobs without one last. The ISO
/// timestamps share one format, so the string compare matches the TS
/// epoch compare.
fn sort_cron_jobs(jobs: &mut [AgentCronJob]) {
  fn key(job: &AgentCronJob) -> (bool, Option<&str>) {
    (job.next_run_at.is_none(), job.next_run_at.as_deref())
  }
  jobs.sort_by(|left, right| key(left).cmp(&key(right)));
}

/// Every scheduled job in the agent's session artifacts (per-session and
/// per-child RLM partitions, two levels). `scheduled-jobs.json` is the only
/// write path; this scan only reads it.
pub(crate) fn scan_scheduled_jobs(agent_dir: &Path) -> Vec<AgentCronJob> {
  let artifacts_root = agent_dir.join("session-artifacts");
  let Ok(entries) = std::fs::read_dir(&artifacts_root) else {
    return Vec::new();
  };
  let mut jobs = Vec::new();
  for partition in entries.flatten() {
    for path in scheduled_job_files(&partition.path()) {
      jobs.extend(read_scheduled_jobs_artifact(&path));
    }
  }
  jobs
}

/// The `scheduled-jobs.json` files one level under an artifacts partition
/// root entry (per-session and per-child partitions).
fn scheduled_job_files(partition: &Path) -> Vec<PathBuf> {
  let mut paths = vec![partition.join("scheduled-jobs.json")];
  if let Ok(children) = std::fs::read_dir(partition) {
    for child in children.flatten() {
      paths.push(child.path().join("scheduled-jobs.json"));
    }
  }
  paths.into_iter().filter(|path| path.is_file()).collect()
}

impl Supervisor {
  /// The boot's dormant-scheduled-jobs report (the no-auto-resume
  /// contract): scan `scheduled-jobs.json` for ACTIVE jobs that read as
  /// DUE and whose session has no live worker — and report them, never
  /// wake them. A daemon boot never creates a worker for a session the
  /// user did not ask for: a schedule fires only while its session is
  /// live (the worker's own in-process scheduler claims due jobs once the
  /// user resumes the session), and the dormant rows stay surfaced by
  /// the agents-view heartbeat catalog (`heartbeats_list`'s passive rows)
  /// instead of auto-firing. Runs after the boot's adoption pass, so a
  /// due job on an adopted live session is not reported.
  pub(crate) async fn report_dormant_scheduled_jobs(self: &Arc<Self>) {
    let jobs = scan_scheduled_jobs(&self.options.agent_dir);
    let now = crate::util::now_ms();
    let live = self.live_session_files().await;
    let dormant: Vec<&AgentCronJob> = jobs
      .iter()
      .filter(|job| {
        eukhe_core::cron::is_due_job(job, now)
          && !job.session_file.is_empty()
          && !live.contains(
            &crate::lease::canonical_session_path(Path::new(&job.session_file))
              .to_string_lossy()
              .to_string(),
          )
      })
      .collect();
    if dormant.is_empty() {
      return;
    }
    for job in &dormant {
      self.log_line(&format!(
                "scheduled job {} on {} is due but stays dormant: no session auto-boots on daemon start (resume the session to arm its schedule; the heartbeat catalog surfaces it)",
                job.id, job.session_file
            ));
    }
    self.log_line(&format!(
      "{} due scheduled job(s) stayed dormant on not-running sessions (no auto-resume)",
      dormant.len()
    ));
  }

  /// `collectPassiveScheduledJobs`: the scheduled jobs stored under the
  /// session-artifacts tree whose session file still exists, is still
  /// active, and has no live worker. Live workers own their jobs; the
  /// supervisor only merges what no worker can list.
  async fn collect_passive_scheduled_jobs(&self, include_inactive: bool) -> Vec<PassiveJob> {
    let resident_files = self.registry.session_files().await;
    let agent_dir = self.options.agent_dir.clone();
    let scan = tokio::task::spawn_blocking(move || {
      let resident_files: HashSet<String> = resident_files
        .iter()
        .map(|file| canonical_session_file_string(file))
        .collect();
      let candidates = Self::scan_passive_candidates(&agent_dir, include_inactive);
      (resident_files, candidates)
    });
    let (resident_files, candidates) = scan.await.unwrap();
    self
      .classify_passive_candidates(candidates, &resident_files)
      .await
  }

  /// Filesystem work stays in the blocking pool; ownership is classified
  /// afterward, when workers registered during the scan are visible.
  fn scan_passive_candidates(agent_dir: &Path, include_inactive: bool) -> Vec<PassiveJob> {
    let mut out = Vec::new();
    for job in scan_scheduled_jobs(agent_dir) {
      if !listed_job(&job, include_inactive) {
        continue;
      }
      // The session still exists: its storage directory, or a
      // legacy file not imported yet.
      let session_file = Path::new(&job.session_file);
      if !session_file.exists() {
        continue;
      }
      let Some(info) = read_session_info(session_file) else {
        continue;
      };
      if info.state.as_deref() != Some("active") {
        continue;
      }
      let canonical_file = canonical_session_file_string(&job.session_file);
      out.push(PassiveJob {
        job,
        info,
        canonical_session_file: canonical_file,
      });
    }
    out
  }

  async fn classify_passive_candidates(
    &self,
    candidates: Vec<PassiveJob>,
    resident_files: &HashSet<String>,
  ) -> Vec<PassiveJob> {
    let mut out = Vec::new();
    for passive in candidates {
      if resident_files.contains(&passive.canonical_session_file)
        || self
          .registry
          .owns_session_file_path(&passive.job.session_file, &passive.canonical_session_file)
          .await
      {
        continue;
      }
      out.push(passive);
    }
    out
  }

  /// The passive rows a catalog READ serves (TS #2487
  /// `catalogPassiveScheduledJobs`): the shared snapshot when present
  /// (re-scanning in the background once past the refresh window), or
  /// one shared in-flight scan when cold. Mutation arms keep the fresh
  /// scan (TS `collectPassiveScheduledJobs` durable truth).
  pub(crate) async fn passive_catalog_rows(
    self: &Arc<Self>,
    include_inactive: bool,
  ) -> Vec<PassiveJob> {
    {
      let snapshot = self.passive_catalog.lock().unwrap();
      if let Some(snapshot) = snapshot.as_ref() {
        if !snapshot.is_fresh() && !self.shutting_down.load(Ordering::SeqCst) {
          self.spawn_shared_passive_scan();
        }
        return Self::filter_passive_rows_with(include_inactive, &snapshot.rows);
      }
    }
    let mut rows = self.shared_passive_scan().await;
    rows.retain(|passive| listed_job(&passive.job, include_inactive));
    rows
  }

  /// The active-status filter over raw scan rows (TS
  /// `activeScheduledJobs`): the default spelling keeps active and
  /// paused rows, `include_inactive` keeps everything.
  fn filter_passive_rows_with(include_inactive: bool, rows: &[PassiveJob]) -> Vec<PassiveJob> {
    rows
      .iter()
      .filter(|passive| listed_job(&passive.job, include_inactive))
      .cloned()
      .collect()
  }

  /// The shared passive scan (TS `passiveScheduledJobsScan ??=`): one
  /// scan at a time; callers that waited behind the first scan's gate
  /// serve the snapshot it just stored instead of scanning again. The
  /// scan claims the publish epoch when it starts (TS
  /// `claimPassiveScheduledJobsEpoch`): it may store only while it still
  /// owns the newest epoch, so a scan that raced an invalidation never
  /// republishes its pre-mutation rows as a fresh snapshot.
  async fn shared_passive_scan(self: &Arc<Self>) -> Vec<PassiveJob> {
    let _gate = self.passive_scan_gate.lock().await;
    // Double-check: the scan that finished while this caller waited on
    // the gate refreshed the snapshot already.
    let still_fresh = self
      .passive_catalog
      .lock()
      .unwrap()
      .as_ref()
      .is_some_and(PassiveCatalogSnapshot::is_fresh);
    if still_fresh {
      if let Some(snapshot) = self.passive_catalog.lock().unwrap().as_ref() {
        return snapshot.rows.clone();
      }
    }
    let epoch = self.passive_catalog_epoch.fetch_add(1, Ordering::SeqCst) + 1;
    let rows = self.collect_passive_scheduled_jobs(true).await;
    {
      let mut snapshot = self.passive_catalog.lock().unwrap();
      if self.passive_catalog_epoch.load(Ordering::SeqCst) == epoch {
        *snapshot = Some(PassiveCatalogSnapshot {
          rows: rows.clone(),
          scanned_at: std::time::Instant::now(),
        });
      }
    }
    rows
  }

  /// Kick the background stale-while-revalidate refresh (TS `??=`'s one
  /// in-flight scan): a reader that arrives while a refresh is already
  /// queued shares it instead of spawning another task; a failure only
  /// logs, the next read retries.
  fn spawn_shared_passive_scan(self: &Arc<Self>) {
    if self.passive_scan_pending.swap(true, Ordering::SeqCst) {
      return;
    }
    let supervisor = Arc::clone(self);
    tokio::spawn(async move {
      let _ = supervisor.shared_passive_scan().await;
      supervisor
        .passive_scan_pending
        .store(false, Ordering::SeqCst);
    });
  }

  /// Warm the passive scheduled-jobs snapshot at daemon boot (the
  /// input-latency lane): the first selector-less catalog read after boot
  /// would otherwise run the whole session-artifacts scan inline — the
  /// operator's 289-partition tree measured ~835ms inside the client's
  /// open, past the interactive surface's dock fold — while the boot
  /// itself has idle time before the first client arrives. The warmup is
  /// the same shared scan a cold read runs (one scan, generation-stamped,
  /// stored by the identical rules); every later invalidation, mutation,
  /// and stale-while-revalidate refresh keeps its semantics. A client
  /// that connects before the scan lands joins it exactly as today.
  pub(crate) fn spawn_passive_catalog_warmup(self: &Arc<Self>) {
    let supervisor = Arc::clone(self);
    tokio::spawn(async move {
      let _ = supervisor.shared_passive_scan().await;
    });
  }

  /// The boot warmup's adopt-pass ordering (serve's watch dance,
  /// lifted here for the pin below): the warmup only starts once the
  /// boot's adopt pass has settled the registry (or its signal sender
  /// is gone — the fail-open path: a degraded boot keeps the
  /// pre-warmup cold-read behavior, never a colder one).
  pub(crate) async fn wait_for_adoption_signal(signal: &mut tokio::sync::watch::Receiver<bool>) {
    loop {
      if *signal.borrow() {
        return;
      }
      if signal.changed().await.is_err() {
        return;
      }
    }
  }

  /// Invalidate the passive snapshot (TS #2487
  /// `invalidatePassiveScheduledJobs`): claim the publish epoch so an
  /// in-flight scan can no longer store, then drop the snapshot — every
  /// daemon-owned scheduled-job mutation, the saved-session
  /// delete/rename paths, and a worker-residency change call this, so
  /// the next read rescans instead of serving pre-mutation rows.
  pub(crate) fn invalidate_passive_catalog(&self) {
    self.passive_catalog_epoch.fetch_add(1, Ordering::SeqCst);
    *self.passive_catalog.lock().unwrap() = None;
  }

  /// A passive job's artifact store (TS `AgentCronJobStore
  /// .forSessionArtifacts()` + `registerSessionArtifact`): the same
  /// partitioned store the owning worker uses, so a passive mutation is
  /// the durable write a woken worker would have made.
  fn passive_job_store(info: &crate::session_store::SessionInfo) -> AgentCronJobStore {
    let store = AgentCronJobStore::for_session_artifacts();
    if let Some(dir) = session_artifact_dir(&info.path, &info.id) {
      store.register_session_artifact(&info.id, &dir);
    }
    store
  }

  /// `broadcastHeartbeatsChanged` (TS #2487): every daemon-owned
  /// scheduled-job mutation AND a worker-residency change lands here —
  /// the passive snapshot drops (claiming its epoch) so the next read
  /// rescans instead of serving pre-mutation rows, and every connected
  /// client re-reads the catalog (the TS site writes the
  /// `heartbeats_changed` frame to each client in its set, with no
  /// scheduling-surface filter: a re-read that arrives on any
  /// connection is what keeps a session-scoped catalog view fresh too).
  pub(crate) fn broadcast_heartbeats_changed(&self) {
    self.invalidate_passive_catalog();
    let _ = self.events.send((
      crate::supervisor::ClientRouting::Broadcast,
      std::sync::Arc::new(json!({ "type": "heartbeats_changed" })),
    ));
  }

  /// Forward one command to a resident with the catalog timeout,
  /// answering its response (TS `forwardToWorker(worker, command, 5000)`).
  pub(crate) async fn forward_with_catalog_timeout(
    &self,
    resident: &Arc<ResidentWorker>,
    command: &DaemonCommand,
    client_id: &str,
  ) -> DaemonResponse {
    self
      .forward_client_command(resident, command, client_id, CATALOG_FORWARD_TIMEOUT_MS)
      .await
  }

  /// Selector-less `cron_list` (TS supervisor arm): merge every live
  /// worker's jobs with the passive ones and answer the sorted catalog.
  pub(crate) async fn handle_cron_list_catalog(
    self: &Arc<Self>,
    command: &DaemonCommand,
    client_id: &str,
    command_id: &str,
    type_name: &str,
  ) -> (Vec<Value>, bool) {
    let include_inactive = matches!(
      command,
      DaemonCommand::CronList {
        include_inactive: Some(true),
        ..
      }
    );
    let mut jobs: Vec<AgentCronJob> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut add_job = |job: AgentCronJob| {
      if seen.insert(job.id.clone()) {
        jobs.push(job);
      }
    };
    let listing_command = unfiltered_cron_list();
    for resident in self.live_workers_in_creation_order().await {
      let generation = resident.cron_snapshot_generation.load(Ordering::Relaxed);
      let served_slice = {
        let snapshot = resident.cron_snapshot.lock().await;
        snapshot
          .as_ref()
          .filter(|snapshot| {
            snapshot.generation == resident.cron_snapshot_generation.load(Ordering::Relaxed)
          })
          .map(|snapshot| snapshot.jobs.clone())
      };
      let worker_jobs = if let Some(jobs) = served_slice {
        jobs
      } else {
        let response = self
          .forward_with_catalog_timeout(&resident, &listing_command, client_id)
          .await;
        if !response.success {
          self.log_line(&format!(
            "Could not list scheduled jobs from a worker: {}",
            response.error.unwrap_or_default()
          ));
          continue;
        }
        let parsed: Vec<AgentCronJob> = catalog_rows(response.data, "jobs")
          .into_iter()
          .filter_map(|row| serde_json::from_value(row).ok())
          .collect();
        resident
          .store_cron_snapshot(parsed.clone(), generation)
          .await;
        parsed
      };
      worker_jobs
        .into_iter()
        .filter(|job| listed_job(job, include_inactive))
        .for_each(&mut add_job);
    }
    for passive in self.passive_catalog_rows(include_inactive).await {
      add_job(passive.job);
    }
    sort_cron_jobs(&mut jobs);
    let jobs: Vec<Value> = jobs.into_iter().map(|job| job_wire(&job)).collect();
    catalog_success(command_id, type_name, json!({ "jobs": jobs }))
  }

  /// Selector-less `heartbeats_list` (TS supervisor arm): merge every
  /// live worker's heartbeats with the passive heartbeat jobs; the
  /// passive rows carry the saved session's name and first message.
  ///
  /// Each worker serves its last-good snapshot when it cannot answer a
  /// fresh list (TS `worker.heartbeatSnapshot`): a busy turn must not
  /// empty the merged catalog while the worker's scheduler keeps firing.
  /// A worker with no usable snapshot fails the whole response (TS
  /// `failed`), so the client keeps its own last catalog instead of
  /// reading a partial merge as an emptied one.
  pub(crate) async fn handle_heartbeats_list_catalog(
    self: &Arc<Self>,
    command: &DaemonCommand,
    client_id: &str,
    command_id: &str,
    type_name: &str,
  ) -> (Vec<Value>, bool) {
    let mut heartbeats: Vec<Value> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut failed: Option<DaemonResponse> = None;
    for resident in self.live_workers_in_creation_order().await {
      let generation = resident
        .heartbeat_snapshot_generation
        .load(Ordering::Relaxed);
      let list = if let Some(rows) = current_heartbeats(&resident).await {
        rows
      } else {
        let response = self
          .forward_with_catalog_timeout(&resident, command, client_id)
          .await;
        // TS `heartbeatsFromResponse`: a success without a rows array is
        // an empty catalog (a good snapshot), not a failure.
        if response.success {
          catalog_rows(response.data, "heartbeats")
        } else {
          self.log_line(&format!(
            "Could not list heartbeats from a worker: {}",
            response.error.as_deref().unwrap_or_default()
          ));
          let Some(rows) = current_heartbeats(&resident).await else {
            failed.get_or_insert(response);
            continue;
          };
          rows
        }
      };
      resident
        .store_heartbeat_snapshot(list.clone(), generation)
        .await;
      for heartbeat in list {
        let Some(id) = heartbeat
          .get("job")
          .and_then(|job| job.get("id"))
          .and_then(Value::as_str)
          .map(str::to_string)
        else {
          continue;
        };
        if seen.insert(id) {
          heartbeats.push(heartbeat);
        }
      }
    }
    if let Some(mut response) = failed {
      response.id = Some(command_id.to_string());
      return local_reply(&response);
    }
    for passive in self.passive_catalog_rows(false).await {
      if !is_heartbeat_cron_job(&passive.job) || !seen.insert(passive.job.id.clone()) {
        continue;
      }
      let mut heartbeat = json!({
          "job": job_wire(&passive.job),
      });
      if let Some(name) = passive.info.name.as_deref() {
        heartbeat["sessionName"] = json!(name);
      }
      if !passive.info.first_message.is_empty() {
        heartbeat["firstMessage"] = json!(passive.info.first_message);
      }
      heartbeats.push(heartbeat);
    }
    catalog_success(command_id, type_name, json!({ "heartbeats": heartbeats }))
  }

  /// `heartbeat_manage` (TS supervisor arm): a passive job is managed
  /// against its durable store - no worker wake just to flip a status;
  /// anything else resolves the live worker and forwards.
  pub(crate) async fn handle_heartbeat_manage_catalog(
    self: &Arc<Self>,
    command: &DaemonCommand,
    client_id: &str,
    attached: &Arc<crate::supervisor::subscribers::ClientSubscriptions>,
    command_id: &str,
    type_name: &str,
  ) -> (Vec<Value>, bool) {
    let DaemonCommand::HeartbeatManage {
      active_session_id,
      job_id,
      action,
      ..
    } = command
    else {
      return catalog_failure(command_id, type_name, "invalid command");
    };
    let passive = self
      .collect_passive_scheduled_jobs(false)
      .await
      .into_iter()
      .find(|passive| {
        passive.job.id == *job_id && passive.job.active_session_id == *active_session_id
      });
    if let Some(passive) = passive {
      // Recheck live ownership right before the shared-store write: a
      // worker that registered after the passive scan owns its job.
      let owned_elsewhere = self
        .registry
        .owns_session_file_path(&passive.job.session_file, &passive.canonical_session_file)
        .await;
      if !owned_elsewhere {
        let store = Self::passive_job_store(&passive.info);
        // A passive row that cannot be managed falls through to the
        // live-worker route (TS: the same `if (heartbeat)` guard).
        if let Ok(Some(heartbeat)) = store.manage_heartbeat(
          active_session_id,
          job_id,
          // The TS store treats any non-pause/non-stop action
          // as resume.
          wire_heartbeat_action(action.as_str()).unwrap_or(HeartbeatManagementAction::Resume),
          crate::util::now_ms(),
        ) {
          self.broadcast_heartbeats_changed();
          return catalog_success(
            command_id,
            type_name,
            json!({
                "heartbeat": job_wire(&heartbeat),
            }),
          );
        }
      }
    }
    // No passive job managed: the live worker owns the heartbeat.
    self
      .route_client_command(command, client_id, attached, command_id, type_name, None)
      .await
  }

  /// `cron_add` (TS supervisor arm): forward to the resolved worker and
  /// promote the owned session when the command asks for it (TS
  /// `promoteOwnedWorker` after a successful add).
  pub(crate) async fn handle_cron_add_catalog(
    self: &Arc<Self>,
    command: &DaemonCommand,
    client_id: &str,
    attached: &Arc<crate::supervisor::subscribers::ClientSubscriptions>,
    command_id: &str,
    type_name: &str,
  ) -> (Vec<Value>, bool) {
    self
      .route_scheduled_add(command, client_id, attached, command_id, type_name)
      .await
  }

  /// `heartbeat_set` (TS supervisor arm): the same forward-plus-promote
  /// path as `cron_add`.
  pub(crate) async fn handle_heartbeat_set_catalog(
    self: &Arc<Self>,
    command: &DaemonCommand,
    client_id: &str,
    attached: &Arc<crate::supervisor::subscribers::ClientSubscriptions>,
    command_id: &str,
    type_name: &str,
  ) -> (Vec<Value>, bool) {
    self
      .route_scheduled_add(command, client_id, attached, command_id, type_name)
      .await
  }

  /// The shared `cron_add`/`heartbeat_set` supervisor path: resolve and
  /// forward, then promote the owner when the command carried
  /// `promoteOwnedSession` and the worker answered success.
  async fn route_scheduled_add(
    self: &Arc<Self>,
    command: &DaemonCommand,
    client_id: &str,
    attached: &Arc<crate::supervisor::subscribers::ClientSubscriptions>,
    command_id: &str,
    type_name: &str,
  ) -> (Vec<Value>, bool) {
    let promote = matches!(
      command,
      DaemonCommand::CronAdd {
        promote_owned_session: Some(true),
        ..
      } | DaemonCommand::HeartbeatSet {
        promote_owned_session: Some(true),
        ..
      }
    );
    let outcome = self
      .route_client_command(command, client_id, attached, command_id, type_name, None)
      .await;
    if !promote {
      return outcome;
    }
    let succeeded = outcome
      .0
      .first()
      .is_some_and(|line| line.get("success").and_then(Value::as_bool) == Some(true));
    if !succeeded {
      return outcome;
    }
    let selector = command.active_session_id().map_or_default(str::to_string);
    let promoted = match self.registry.resolve(&selector).await {
      Ok(resident) => self.promote_owned_worker(&resident, client_id).await,
      Err(_) => Ok(()), // the worker it answered for is gone; nothing to promote
    };
    if let Err(error) = promoted {
      return catalog_failure(command_id, type_name, &error.to_string());
    }
    outcome
  }

  /// `promoteOwnedWorker` (TS supervisor helper): clear this client's
  /// ownership, persist the descriptor, and stamp the promotion marker.
  pub(crate) async fn promote_owned_worker(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    client_id: &str,
  ) -> Result<(), PromoteError> {
    let mut descriptor = resident.descriptor.lock().await;
    match descriptor.owner_client_id.clone() {
      Some(owner) if owner == client_id => {
        let old_promoted = descriptor.rest.get("promotedOwnerClientId").cloned();
        descriptor.owner_client_id = None;
        descriptor
          .rest
          .insert("promotedOwnerClientId".to_string(), json!(owner));
        if let Err(source) =
          crate::descriptor::persist_worker(&resident.descriptor_path, &descriptor)
        {
          descriptor.owner_client_id = Some(owner);
          match old_promoted {
            Some(value) => {
              descriptor
                .rest
                .insert("promotedOwnerClientId".to_string(), value);
            }
            None => {
              descriptor.rest.remove("promotedOwnerClientId");
            }
          }
          return Err(PromoteError::Persist { source });
        }
        Ok(())
      }
      // An already-promoted session stays promoted; a foreign owner
      // was never this client's to promote.
      None
        if descriptor
          .rest
          .get("promotedOwnerClientId")
          .and_then(Value::as_str)
          == Some(client_id) =>
      {
        Ok(())
      }
      _ => Err(PromoteError::NotOwner),
    }
  }

  /// Selector-less `cron_cancel` (TS supervisor arm): find the live
  /// worker that owns the job (by listing its catalog, inactive
  /// included), else cancel the passive job in its durable store, else
  /// answer the TS unknown-job error.
  pub(crate) async fn handle_cron_cancel_catalog(
    self: &Arc<Self>,
    command: &DaemonCommand,
    client_id: &str,
    command_id: &str,
    type_name: &str,
  ) -> (Vec<Value>, bool) {
    let DaemonCommand::CronCancel { job_id, .. } = command else {
      return catalog_failure(command_id, type_name, "invalid command");
    };
    // The owner search lists each worker's catalog with the inactive
    // cut open (TS forwards `{ type: "cron_list", includeInactive: true }`).
    let listing_command = unfiltered_cron_list();
    for resident in self.live_workers_in_creation_order().await {
      let listing = self
        .forward_with_catalog_timeout(&resident, &listing_command, client_id)
        .await;
      if !listing.success {
        continue;
      }
      // Owner search only needs the id, even on an otherwise malformed row.
      let owns_job = catalog_rows(listing.data, "jobs")
        .iter()
        .any(|job| job.get("id").and_then(Value::as_str) == Some(job_id));
      if !owns_job {
        continue;
      }
      let mut response = self
        .forward_with_catalog_timeout(&resident, command, client_id)
        .await;
      response.id = Some(command_id.to_string());
      return local_reply(&response);
    }
    let passive = self
      .collect_passive_scheduled_jobs(true)
      .await
      .into_iter()
      .find(|passive| passive.job.id == *job_id);
    if let Some(passive) = passive {
      let store = Self::passive_job_store(&passive.info);
      match store.cancel(job_id, crate::util::now_ms()) {
        Ok(Some(job)) => {
          self.broadcast_heartbeats_changed();
          return catalog_success(
            command_id,
            type_name,
            json!({
                "job": job_wire(&job),
            }),
          );
        }
        Ok(None) => {}
        Err(error) => {
          return catalog_failure(command_id, type_name, &error.to_string());
        }
      }
    }
    catalog_failure(
      command_id,
      type_name,
      &format!("No cron job found: {job_id}"),
    )
  }
}

#[cfg(test)]
#[path = "scheduling_catalog_tests.rs"]
mod tests;
