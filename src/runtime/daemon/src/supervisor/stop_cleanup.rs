use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::orchestration::cron::store::{AgentCronJobStore, CancelJobsFilter};
use eukhe_core::storage::{import_legacy_session, SessionLocation};

use crate::lease::canonical_session_path;
use crate::rlm_ledger::RlmSpawnLedger;
use crate::scheduling::scheduled_jobs::session_artifact_dir;
use crate::session_store::{block_on_storage, is_durable_storage, read_session_info};
use crate::supervisor::registry::ResidentWorker;
use crate::supervisor::Supervisor;
use crate::worker::durable_host::meta::{commit_offline_meta, OfflineMetaChange};

struct TreeMember {
  session_id: String,
  session_file: PathBuf,
}

fn children_by_parent(
  agent_dir: &Path,
  sessions_dir: &Path,
) -> HashMap<String, Vec<(String, PathBuf)>> {
  let ledger = RlmSpawnLedger::new(agent_dir, sessions_dir, |_| {});
  let mut map: HashMap<String, Vec<(String, PathBuf)>> = HashMap::new();
  let Ok(edges) = ledger.edges(false) else {
    return map;
  };
  for edge in edges {
    let child = PathBuf::from(&edge.child);
    let parent = canonical_session_path(Path::new(&edge.parent));
    map
      .entry(parent.to_string_lossy().to_string())
      .or_default()
      .push((edge.child_id, child));
  }
  map
}

fn session_tree(
  agent_dir: &Path,
  sessions_dir: &Path,
  root_session_file: &Path,
) -> Vec<TreeMember> {
  let mut members = Vec::new();
  let root = canonical_session_path(root_session_file);
  let root_id = read_session_info(&root).map_or_else(
    || {
      root
        .file_stem()
        .map_or_default(|stem| stem.to_string_lossy().to_string())
    },
    |info| info.id,
  );
  if root_id.is_empty() {
    return members;
  }
  members.push(TreeMember {
    session_id: root_id,
    session_file: root.clone(),
  });
  let by_parent = children_by_parent(agent_dir, sessions_dir);
  let mut queue = vec![root.to_string_lossy().to_string()];
  let mut visited: HashSet<String> = queue.iter().cloned().collect();
  while let Some(parent) = queue.pop() {
    for (_child_id, child_file) in by_parent.get(&parent).cloned().unwrap_or_default() {
      let child = canonical_session_path(&child_file);
      let child_key = child.to_string_lossy().to_string();
      if visited.contains(&child_key) {
        continue;
      }
      visited.insert(child_key.clone());
      let Some(info) = read_session_info(&child) else {
        continue;
      };
      members.push(TreeMember {
        session_id: info.id,
        session_file: child,
      });
      queue.push(child_key);
    }
  }
  members
}

pub(crate) fn cancel_scheduled_jobs_for_tree(
  agent_dir: &Path,
  sessions_dir: &Path,
  root_session_file: &Path,
  live_files: &HashSet<String>,
) -> Result<usize> {
  let members = session_tree(agent_dir, sessions_dir, root_session_file);
  if members.iter().any(|member| {
    live_files.contains(
      &canonical_session_path(&member.session_file)
        .to_string_lossy()
        .to_string(),
    )
  }) {
    return Ok(0);
  }
  let store = AgentCronJobStore::for_session_artifacts();
  let mut registered = false;
  for member in &members {
    let Some(dir) = session_artifact_dir(&member.session_file, &member.session_id) else {
      continue;
    };
    if !dir
      .join(eukhe_core::orchestration::cron::store::SESSION_SCHEDULED_JOBS_FILENAME)
      .is_file()
    {
      continue;
    }
    store.register_session_artifact(&member.session_id, &dir);
    registered = true;
  }
  if !registered {
    return Ok(0);
  }
  let now = crate::util::now_ms();
  let mut cancelled = 0;
  for member in &members {
    cancelled += store
      .cancel_jobs_for_session(
        &CancelJobsFilter {
          active_session_id: None,
          session_id: Some(member.session_id.clone()),
          session_file: Some(member.session_file.to_string_lossy().to_string()),
        },
        now,
      )?
      .len();
  }
  Ok(cancelled)
}

pub(crate) fn ensure_archived_state(agent_dir: &Path, root_session_file: &Path) -> Result<()> {
  let path = canonical_session_path(root_session_file);
  let location = SessionLocation::from_path(path);
  let dir = location.storage_dir();
  let legacy = match &location {
    SessionLocation::Legacy(file) if !is_durable_storage(&dir) => {
      if !file.is_file() {
        return Ok(());
      }
      Some(file)
    }
    SessionLocation::Legacy(_) => None,
    SessionLocation::Durable(_) => {
      if !is_durable_storage(&dir) {
        return Ok(());
      }
      None
    }
  };
  let state_source = legacy.map_or(dir.as_path(), PathBuf::as_path);
  if read_session_info(state_source)
    .and_then(|info| info.state)
    .as_deref()
    == Some("archived")
  {
    return Ok(());
  }
  let _lease = crate::lease::acquire_runtime_session_lease(&dir, agent_dir)?;
  block_on_storage(async {
    if let Some(legacy) = legacy.filter(|_| !is_durable_storage(&dir)) {
      import_legacy_session(legacy, &dir, &BACKGROUND_CONTEXT).await?;
    }
    commit_offline_meta(&dir, OfflineMetaChange::Archive, &BACKGROUND_CONTEXT).await
  })?
}

pub(crate) fn finalize_archived_stop(
  agent_dir: &Path,
  sessions_dir: &Path,
  root_session_file: &Path,
  live_files: &HashSet<String>,
) -> (usize, Option<anyhow::Error>) {
  let cancelled =
    cancel_scheduled_jobs_for_tree(agent_dir, sessions_dir, root_session_file, live_files);
  let (cancelled, cancel_error) =
    (cancelled).map_or_else(|error| (0, Some(error)), |count| (count, None));
  let covered = session_tree(agent_dir, sessions_dir, root_session_file)
    .iter()
    .any(|member| {
      live_files.contains(
        &canonical_session_path(&member.session_file)
          .to_string_lossy()
          .to_string(),
      )
    });
  if covered {
    return (cancelled, cancel_error);
  }
  let archive_error = ensure_archived_state(agent_dir, root_session_file).err();
  (cancelled, cancel_error.or(archive_error))
}

pub(crate) struct DeletedChild {
  pub child_id: String,
}

pub(crate) fn append_deleted_child_usage_amendments(
  ledger: &RlmSpawnLedger,
  session_file: &str,
  child_id: &str,
) -> Option<usize> {
  let path = canonical_session_path(Path::new(session_file));
  let edges = ledger.edges(true).ok()?;
  let mut tombstoned = Vec::new();
  for edge in edges {
    let edge_deleted = edge.deleted.is_some();
    let edge_at_path = canonical_session_path(Path::new(&edge.child)) == path;
    let edge_named = child_id.is_empty() || edge.child_id == child_id;
    if edge_deleted && edge_at_path && edge_named {
      tombstoned.push(edge);
    }
  }
  if tombstoned.is_empty() {
    return None;
  }
  let summary = crate::session_usage::read_session_usage(&path)
    .and_then(|totals| crate::session_usage::session_usage_summary_from(&totals.own));
  let mut captured = 0usize;
  for edge in &tombstoned {
    let Some(reason) = edge.deleted else {
      continue;
    };
    let Some(summary) = &summary else {
      continue;
    };
    if ledger
      .append_delete_with_usage(&edge.child_id, &edge.child, reason, summary)
      .is_err()
    {
      continue;
    }
    captured += 1;
  }
  Some(captured)
}

#[derive(Clone, Copy)]
pub(crate) enum StopIntent {
  Archive,
  PreserveArchive,
}

impl Supervisor {
  pub(crate) async fn live_session_files(self: &Arc<Self>) -> HashSet<String> {
    let mut live: HashSet<String> = HashSet::new();
    for resident in self.registry.list().await {
      let owned = resident
        .descriptor
        .lock()
        .await
        .session_file
        .clone()
        .unwrap_or_default();
      if owned.is_empty() {
        continue;
      }
      live.insert(
        canonical_session_path(Path::new(&owned))
          .to_string_lossy()
          .to_string(),
      );
    }
    live
  }

  pub(crate) async fn persist_stop_tombstone(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    intent: StopIntent,
  ) -> anyhow::Result<()> {
    let mut descriptor = resident.descriptor.lock().await;
    Self::commit_stop_tombstone(resident, &mut descriptor, intent)
  }

  pub(crate) fn commit_stop_tombstone(
    resident: &ResidentWorker,
    descriptor: &mut eukhe_types::daemon::DaemonWorkerDescriptor,
    intent: StopIntent,
  ) -> anyhow::Result<()> {
    let had_durable_timestamp = descriptor.stop_requested_at.is_some();
    let old_archive_on_stop = descriptor.archive_on_stop;
    if !had_durable_timestamp {
      descriptor.stop_requested_at = Some(crate::util::now_iso());
    }
    let (archive, require_write) = match intent {
      StopIntent::Archive => (true, true),
      StopIntent::PreserveArchive => (old_archive_on_stop.unwrap_or(false), !had_durable_timestamp),
    };
    descriptor.archive_on_stop = Some(archive);
    if let Err(error) = crate::descriptor::persist_worker(&resident.descriptor_path, descriptor) {
      if !had_durable_timestamp {
        descriptor.stop_requested_at = None;
      }
      descriptor.archive_on_stop = old_archive_on_stop;
      if require_write {
        return Err(error);
      }
    }
    resident
      .intentional_stop
      .store(true, std::sync::atomic::Ordering::SeqCst);
    Ok(())
  }

  pub(crate) async fn finalize_worker_stop(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    deleted_child: Option<&DeletedChild>,
  ) -> bool {
    let root_session_file = resident
      .descriptor
      .lock()
      .await
      .session_file
      .clone()
      .unwrap_or_default();
    if root_session_file.is_empty() {
      return true;
    }
    let sessions_dir = match crate::paths::sessions_dir(&self.options.agent_dir) {
      Ok(dir) => dir,
      Err(error) => {
        self.log_line(&format!(
          "stop finalize: could not resolve the sessions dir: {error:#}"
        ));
        return false;
      }
    };
    let live = self.live_session_files().await;
    let (cancelled, archive_error) = finalize_archived_stop(
      &self.options.agent_dir,
      &sessions_dir,
      Path::new(&root_session_file),
      &live,
    );
    if cancelled > 0 {
      self.log_line(&format!(
        "stop finalize: cancelled {cancelled} scheduled job(s) of {root_session_file}"
      ));
    }
    let settled = if let Some(error) = archive_error {
      {
        self.log_line(&format!(
          "stop finalize: could not archive {root_session_file}: {error:#}"
        ));
        false
      }
    } else {
      true
    };
    match deleted_child {
      Some(deleted) => {
        self
          .capture_deleted_child_usage(&root_session_file, &deleted.child_id)
          .await;
        crate::workspace::saved_session_commands::remove_session_artifacts(Path::new(
          &root_session_file,
        ));
      }
      None => {
        if let Some(child_id) = self.tombstoned_child_at(&root_session_file).await {
          self
            .capture_deleted_child_usage(&root_session_file, &child_id)
            .await;
          crate::workspace::saved_session_commands::remove_session_artifacts(Path::new(
            &root_session_file,
          ));
        }
      }
    }
    settled
  }

  async fn tombstoned_child_at(self: &Arc<Self>, session_file: &str) -> Option<String> {
    let ledger = self.rlm_spawn_ledger_for(None).await.ok()?;
    let path = crate::lease::canonical_session_path(Path::new(session_file));
    let edges = ledger.edges(true).ok()?;
    edges
      .iter()
      .find(|edge| {
        edge.deleted.is_some()
          && crate::lease::canonical_session_path(Path::new(&edge.child)) == path
      })
      .map(|edge| edge.child_id.clone())
  }

  pub(crate) async fn capture_deleted_child_usage(
    self: &Arc<Self>,
    session_file: &str,
    child_id: &str,
  ) {
    let Ok(ledger) = self.rlm_spawn_ledger_for(None).await else {
      self.log_line("deleted-child capture: could not resolve the spawn ledger");
      return;
    };
    let session_file = session_file.to_string();
    let child_id = child_id.to_string();
    let captured = tokio::task::spawn_blocking(move || {
      append_deleted_child_usage_amendments(&ledger, &session_file, &child_id)
    })
    .await;
    if let Err(error) = captured {
      self.log_line(&format!(
        "deleted-child capture: the capture task failed: {error}"
      ));
    }
  }

  pub(crate) async fn finalize_owned_stop(self: &Arc<Self>, resident: &Arc<ResidentWorker>) {
    let root_session_file = resident
      .descriptor
      .lock()
      .await
      .session_file
      .clone()
      .unwrap_or_default();
    if root_session_file.is_empty() {
      return;
    }
    let Ok(sessions_dir) = crate::paths::sessions_dir(&self.options.agent_dir) else {
      return;
    };
    let mut live = self.live_session_files().await;
    live.remove(
      &canonical_session_path(Path::new(&root_session_file))
        .to_string_lossy()
        .to_string(),
    );
    let cancelled = cancel_scheduled_jobs_for_tree(
      &self.options.agent_dir,
      &sessions_dir,
      Path::new(&root_session_file),
      &live,
    );
    let cancelled = match cancelled {
      Ok(count) => count,
      Err(error) => {
        self.log_line(&format!("owned stop: cron cancel failed: {error}"));
        return;
      }
    };
    if cancelled > 0 {
      self.log_line(&format!(
        "owned stop: cancelled {cancelled} scheduled job(s) of {root_session_file}"
      ));
    }
  }
}

#[cfg(test)]
mod tests;
