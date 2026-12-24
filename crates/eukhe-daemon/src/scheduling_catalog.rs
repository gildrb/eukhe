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

const CATALOG_FORWARD_TIMEOUT_MS: u64 = 5000;

#[derive(Debug, thiserror::Error)]
pub(crate) enum PromoteError {
  #[error("{source}")]
  Persist {
    #[source]
    source: anyhow::Error,
  },
  #[error("Session is not owned by this client")]
  NotOwner,
}

#[derive(Clone)]
pub(crate) struct PassiveJob {
  pub(crate) job: AgentCronJob,
  pub(crate) info: crate::session_store::SessionInfo,
  canonical_session_file: String,
}

pub(crate) struct PassiveCatalogSnapshot {
  pub(crate) rows: Vec<PassiveJob>,
  pub(crate) scanned_at: std::time::Instant,
}

const PASSIVE_CATALOG_REFRESH_MS: u64 = 5_000;

impl PassiveCatalogSnapshot {
  fn is_fresh(&self) -> bool {
    self.scanned_at.elapsed() < std::time::Duration::from_millis(PASSIVE_CATALOG_REFRESH_MS)
  }
}

fn listed_job(job: &AgentCronJob, include_inactive: bool) -> bool {
  include_inactive || job_is_live(job)
}

fn unfiltered_cron_list() -> DaemonCommand {
  DaemonCommand::CronList {
    id: None,
    active_session_id: None,
    include_inactive: Some(true),
    rest: Map::default(),
  }
}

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

fn sort_cron_jobs(jobs: &mut [AgentCronJob]) {
  fn key(job: &AgentCronJob) -> (bool, Option<&str>) {
    (job.next_run_at.is_none(), job.next_run_at.as_deref())
  }
  jobs.sort_by(|left, right| key(left).cmp(&key(right)));
}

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

  fn scan_passive_candidates(agent_dir: &Path, include_inactive: bool) -> Vec<PassiveJob> {
    let mut out = Vec::new();
    for job in scan_scheduled_jobs(agent_dir) {
      if !listed_job(&job, include_inactive) {
        continue;
      }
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

  fn filter_passive_rows_with(include_inactive: bool, rows: &[PassiveJob]) -> Vec<PassiveJob> {
    rows
      .iter()
      .filter(|passive| listed_job(&passive.job, include_inactive))
      .cloned()
      .collect()
  }

  async fn shared_passive_scan(self: &Arc<Self>) -> Vec<PassiveJob> {
    let _gate = self.passive_scan_gate.lock().await;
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

  pub(crate) fn spawn_passive_catalog_warmup(self: &Arc<Self>) {
    let supervisor = Arc::clone(self);
    tokio::spawn(async move {
      let _ = supervisor.shared_passive_scan().await;
    });
  }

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

  pub(crate) fn invalidate_passive_catalog(&self) {
    self.passive_catalog_epoch.fetch_add(1, Ordering::SeqCst);
    *self.passive_catalog.lock().unwrap() = None;
  }

  fn passive_job_store(info: &crate::session_store::SessionInfo) -> AgentCronJobStore {
    let store = AgentCronJobStore::for_session_artifacts();
    if let Some(dir) = session_artifact_dir(&info.path, &info.id) {
      store.register_session_artifact(&info.id, &dir);
    }
    store
  }

  pub(crate) fn broadcast_heartbeats_changed(&self) {
    self.invalidate_passive_catalog();
    let _ = self.events.send((
      crate::supervisor::ClientRouting::Broadcast,
      std::sync::Arc::new(json!({ "type": "heartbeats_changed" })),
    ));
  }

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
      let owned_elsewhere = self
        .registry
        .owns_session_file_path(&passive.job.session_file, &passive.canonical_session_file)
        .await;
      if !owned_elsewhere {
        let store = Self::passive_job_store(&passive.info);
        if let Ok(Some(heartbeat)) = store.manage_heartbeat(
          active_session_id,
          job_id,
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
    self
      .route_client_command(command, client_id, attached, command_id, type_name, None)
      .await
  }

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
      Err(_) => Ok(()),
    };
    if let Err(error) = promoted {
      return catalog_failure(command_id, type_name, &error.to_string());
    }
    outcome
  }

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
    let listing_command = unfiltered_cron_list();
    for resident in self.live_workers_in_creation_order().await {
      let listing = self
        .forward_with_catalog_timeout(&resident, &listing_command, client_id)
        .await;
      if !listing.success {
        continue;
      }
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
mod tests {
  use super::*;

  #[tokio::test(start_paused = true)]
  async fn a_worker_registered_during_the_scan_gets_its_heartbeat_manage() {
    use crate::registry::{ResidentWorker, WorkerReply};
    use crate::supervisor::subscribers::ClientSubscriptions;
    use eukhe_types::daemon::DaemonWorkerDescriptor;

    let dir = tempfile::tempdir().expect("temp dir");
    let agent_dir = dir.path().join("agent");
    let sessions_dir = agent_dir.join("sessions");
    std::fs::create_dir_all(&sessions_dir).expect("sessions dir");
    let session_file = sessions_dir.join("mid-scan.jsonl");
    std::fs::write(
      &session_file,
      [
        json!({
            "type": "session", "version": 3, "id": "mid-scan",
            "timestamp": "2026-10-04T00:00:00.000Z", "cwd": "/c",
        }),
        json!({
            "type": "session_state", "id": "mid-scan",
            "timestamp": "2026-10-04T00:00:01.000Z",
            "state": { "status": "active" },
        }),
      ]
      .iter()
      .map(std::string::ToString::to_string)
      .collect::<Vec<_>>()
      .join("\n")
        + "\n",
    )
    .expect("session file");
    let artifacts = agent_dir.join("session-artifacts").join("mid-scan");
    std::fs::create_dir_all(&artifacts).expect("artifacts partition");
    let job_file = artifacts.join("scheduled-jobs.json");
    let artifact = json!({
        "jobs": [{
            "id": "hb-mid", "status": "active",
            "activeSessionId": "mid-scan", "sessionId": "mid-scan",
            "sessionFile": session_file.display().to_string(),
            "cwd": dir.path().display().to_string(), "prompt": "heartbeat",
            "schedule": { "kind": "interval", "expression": "", "intervalMs": 60000 },
            "createdAt": "2026-10-04T00:00:02.000Z",
            "updatedAt": "2026-10-04T00:00:02.000Z",
            "nextRunAt": "2026-10-04T00:01:02.000Z",
        }],
    })
    .to_string();
    std::fs::write(&job_file, &artifact).expect("scheduled jobs");
    let supervisor = Arc::new(
      Supervisor::new(crate::supervisor::SupervisorOptions {
        socket_path: dir.path().join("daemon.sock"),
        agent_dir: agent_dir.clone(),
      })
      .expect("supervisor"),
    );

    let old_files: HashSet<String> = supervisor
      .registry
      .session_files()
      .await
      .iter()
      .map(|file| canonical_session_file_string(file))
      .collect();
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let (continue_tx, continue_rx) = std::sync::mpsc::channel();
    let scan = tokio::task::spawn_blocking(move || {
      started_tx.send(()).expect("scan start");
      continue_rx.recv().expect("resume scan");
      Supervisor::scan_passive_candidates(&agent_dir, /*include_inactive*/ false)
    });
    started_rx.await.expect("scan started");

    let mut descriptor = json!({
        "version": 2, "workerId": "mid-scan", "pid": 0,
        "socketPath": "/tmp/none.sock",
        "recoveryJournalPath": "/tmp/none.jsonl",
        "supervisorSocketPath": "/tmp/none.sock",
        "authenticationToken": "test", "rootActiveSessionId": "mid-scan",
        "createdAt": "2026-10-04T00:00:00Z",
        "updatedAt": "2026-10-04T00:00:00Z",
        "lifecycle": "ready", "createCommand": {}, "consecutiveFailures": 0,
    });
    descriptor["sessionFile"] = json!(session_file.to_string_lossy());
    let descriptor: DaemonWorkerDescriptor =
      serde_json::from_value(descriptor).expect("descriptor");
    let worker = ResidentWorker::new(
      "mid-scan".to_string(),
      descriptor,
      dir.path().join("worker.json"),
    );
    let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::channel(1);
    *worker.cmd_tx.lock().await = Some(cmd_tx);
    worker.note_connection_live();
    worker.note_session_ready();
    supervisor.registry.insert(Arc::clone(&worker)).await;
    continue_tx.send(()).expect("resume scan");

    let candidates = scan.await.expect("blocking scan");
    assert_eq!(candidates.len(), 1);
    assert!(
      supervisor
        .classify_passive_candidates(candidates, &old_files)
        .await
        .is_empty(),
      "the pre-registration snapshot must not make a live job passive"
    );

    let (seen_tx, seen_rx) = tokio::sync::oneshot::channel();
    let responder = Arc::clone(&worker);
    tokio::spawn(async move {
      let request = cmd_rx.recv().await.expect("forwarded heartbeat_manage");
      seen_tx
        .send(request.command_type.clone())
        .expect("forward observed");
      let reply = responder.pending.lock().await.remove(&request.request_id);
      assert!(
        reply
          .expect("pending forward")
          .send(WorkerReply::Typed(response_success(
            Some(&request.request_id),
            &request.command_type,
            None,
          )))
          .is_ok(),
        "send worker reply"
      );
    });
    let command: DaemonCommand = serde_json::from_value(json!({
        "type": "heartbeat_manage", "activeSessionId": "mid-scan",
        "jobId": "hb-mid", "action": "pause",
    }))
    .expect("heartbeat_manage command");
    let (queue, _receiver) = tokio::sync::mpsc::channel(1);
    let attached = ClientSubscriptions::new("client".to_string(), queue);
    let (response, _) = supervisor
      .handle_heartbeat_manage_catalog(
        &command,
        "client",
        &attached,
        "manage-1",
        "heartbeat_manage",
      )
      .await;
    assert_eq!(
      tokio::time::timeout(std::time::Duration::from_secs(1), seen_rx)
        .await
        .expect("worker did not receive the forward")
        .expect("worker saw forward"),
      "heartbeat_manage"
    );
    assert_eq!(response[0]["success"], true);
    assert_eq!(
      std::fs::read_to_string(job_file).expect("read artifact"),
      artifact
    );
  }

  #[tokio::test]
  async fn the_passive_catalog_warms_at_boot_and_the_first_read_serves_the_snapshot() {
    let dir = tempfile::tempdir().expect("temp dir");
    let agent_dir = dir.path().join("agent");
    let sessions_dir = agent_dir.join("sessions");
    std::fs::create_dir_all(&sessions_dir).expect("sessions dir");
    let session_file = sessions_dir.join("warm-1.jsonl");
    let session_lines = [
      json!({
          "type": "session", "version": 3, "id": "warm-1",
          "timestamp": "2026-10-04T00:00:00.000Z", "cwd": "/c",
      }),
      json!({
          "type": "session_state", "id": "warm-1",
          "timestamp": "2026-10-04T00:00:01.000Z",
          "state": { "status": "active" },
      }),
    ];
    std::fs::write(
      &session_file,
      session_lines
        .iter()
        .map(std::string::ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
        + "\n",
    )
    .expect("session file");
    let artifacts = agent_dir.join("session-artifacts").join("warm-1");
    std::fs::create_dir_all(&artifacts).expect("artifacts partition");
    std::fs::write(
      artifacts.join("scheduled-jobs.json"),
      json!({
          "jobs": [{
              "id": "hb-1",
              "status": "active",
              "activeSessionId": "warm-1",
              "sessionId": "warm-1",
              "sessionFile": session_file.display().to_string(),
              "cwd": dir.path().display().to_string(),
              "prompt": "the warm heartbeat",
              "schedule": { "kind": "interval", "expression": "", "intervalMs": 60000 },
              "createdAt": "2026-10-04T00:00:02.000Z",
              "updatedAt": "2026-10-04T00:00:02.000Z",
              "nextRunAt": "2026-10-04T00:01:02.000Z",
          }],
      })
      .to_string(),
    )
    .expect("scheduled jobs");

    let supervisor = Arc::new(
      Supervisor::new(crate::supervisor::SupervisorOptions {
        socket_path: dir.path().join("daemon.sock"),
        agent_dir: agent_dir.clone(),
      })
      .expect("supervisor"),
    );

    supervisor.spawn_passive_catalog_warmup();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
      let warm_rows = supervisor
        .passive_catalog
        .lock()
        .unwrap()
        .as_ref()
        .map(|snapshot| snapshot.rows.len());
      if warm_rows == Some(1) {
        break;
      }
      assert!(
        std::time::Instant::now() < deadline,
        "the boot warmup never stored the passive snapshot"
      );
      tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    std::fs::remove_file(artifacts.join("scheduled-jobs.json")).expect("delete fixture");
    let rows = supervisor.passive_catalog_rows(false).await;
    assert_eq!(
      rows.len(),
      1,
      "the first read must serve the warm snapshot instead of rescanning"
    );
    assert_eq!(rows[0].job.id, "hb-1");
    assert_eq!(rows[0].job.session_file, session_file.display().to_string());
  }

  #[tokio::test]
  async fn the_boot_warmup_waits_out_the_adopt_pass_before_scanning() {
    let dir = tempfile::tempdir().expect("temp dir");
    let agent_dir = dir.path().join("agent");
    std::fs::create_dir_all(agent_dir.join("sessions")).expect("sessions dir");
    let supervisor = Arc::new(
      Supervisor::new(crate::supervisor::SupervisorOptions {
        socket_path: dir.path().join("daemon.sock"),
        agent_dir: agent_dir.clone(),
      })
      .expect("supervisor"),
    );

    let (adoption_tx, adoption_rx) = tokio::sync::watch::channel(false);

    let mut waiter = {
      let supervisor = Arc::clone(&supervisor);
      let mut adoption_rx = adoption_rx;
      tokio::spawn(async move {
        Supervisor::wait_for_adoption_signal(&mut adoption_rx).await;
        supervisor.spawn_passive_catalog_warmup();
      })
    };
    let still_waiting =
      tokio::time::timeout(std::time::Duration::from_millis(150), &mut waiter).await;
    assert!(
      still_waiting.is_err(),
      "the warmup helper returned before the adopt pass signaled"
    );

    adoption_tx.send(true).expect("signal adoption");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while supervisor.passive_catalog.lock().unwrap().is_none() {
      assert!(
        std::time::Instant::now() < deadline,
        "the warmup never scanned after the adopt pass signaled"
      );
      tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    tokio::time::timeout(std::time::Duration::from_secs(5), waiter)
      .await
      .expect("the warmup waiter never completed")
      .expect("the warmup task");
  }
}
