use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use serde_json::{json, Map, Value};

use eukhe_core::orchestration::cron::store::{
  read_scheduled_jobs_artifact, AgentCronJobStore, HeartbeatManagementAction,
};
use eukhe_core::orchestration::cron::{is_heartbeat_cron_job, AgentCronJob};
use eukhe_types::daemon::DaemonCommand;

use crate::protocol::{local_reply, response_failure, response_success, DaemonResponse};
use crate::scheduling::scheduled_jobs::{
  job_is_live, job_wire, session_artifact_dir, wire_heartbeat_action,
};
use crate::session_store::read_session_info;
use crate::supervisor::registry::{canonical_session_file_string, ResidentWorker};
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
        eukhe_core::orchestration::cron::is_due_job(job, now)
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
    let promoted = match self.resolve_session(&selector).await {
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
      Some(owner) if owner == client_id && !resident.intentional_stop.load(Ordering::SeqCst) => {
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
        self.registry.release_promoted_worker(resident);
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
mod tests;
