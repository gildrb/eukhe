use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;
use std::sync::Arc;

use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_core::storage::{
  import_legacy_session, list_sessions, read_session_document, SessionLocation,
};
use serde_json::{json, Value};

use eukhe_types::daemon::DaemonCommand;

use crate::lease::canonical_session_path;
use crate::protocol::{local_reply, response_failure, response_success};
use crate::session_store::{is_durable_storage, read_session_info};
use crate::supervisor::Supervisor;
use crate::worker::durable_host::meta::{commit_offline_meta, OfflineMetaChange, SESSION_META_DOC};
use crate::worker::{CommandResult, Worker};

struct CatalogReply<'a> {
  command_id: &'a str,
  type_name: &'a str,
}

impl CatalogReply<'_> {
  fn failure(&self, message: &str) -> (Vec<Value>, bool) {
    let response = response_failure(Some(self.command_id), self.type_name, message, None);
    local_reply(&response)
  }

  fn success(&self, data: Option<Value>) -> (Vec<Value>, bool) {
    let response = response_success(Some(self.command_id), self.type_name, data);
    local_reply(&response)
  }
}

const ACTIVE_DELETE_ERROR: &str = "Cannot delete the currently active session";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "Agent name \"{name}\" is unavailable: an agent of that name already exists at depth {depth} under this parent"
)]
pub(crate) struct NameUnavailable {
  pub(crate) name: String,
  pub(crate) depth: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Session not found: {path}")]
pub(crate) struct SessionNotFound {
  pub(crate) path: String,
}

#[derive(Debug, thiserror::Error)]
enum SavedSessionRemoveError {
  #[error("{}", std::io::ErrorKind::NotFound)]
  Missing,
  #[error("remove {}: {source}", path.display())]
  Remove {
    path: PathBuf,
    #[source]
    source: std::io::Error,
  },
}

pub(crate) fn reservation_key(scope: &NameScope) -> String {
  let (parent_type, parent_value) = match (
    scope.depth,
    scope.parent_session_path.as_deref(),
    scope.parent_session_id.as_deref(),
  ) {
    (0, _, _) | (_, None, None) => ("root", String::new()),
    (_, Some(path), _) => (
      "path",
      canonical_session_path(Path::new(path))
        .to_string_lossy()
        .to_string(),
    ),
    (_, None, Some(id)) => ("id", id.to_string()),
  };
  json!([scope.depth, parent_type, parent_value, scope.name]).to_string()
}

pub(crate) struct NameScope {
  pub(crate) id: String,
  pub(crate) name: String,
  pub(crate) depth: u32,
  pub(crate) parent_session_id: Option<String>,
  pub(crate) parent_session_path: Option<String>,
}

fn name_scope_from_summary(summary: &Value, name: String) -> NameScope {
  NameScope {
    id: summary
      .get("sessionId")
      .and_then(Value::as_str)
      .unwrap_or_default()
      .to_string(),
    name,
    depth: summary.get("rlmDepth").and_then(Value::as_u64).unwrap_or(0) as u32,
    parent_session_id: summary
      .get("parentSessionId")
      .and_then(Value::as_str)
      .map(str::to_string),
    parent_session_path: summary
      .get("parentSessionPath")
      .and_then(Value::as_str)
      .map(str::to_string),
  }
}

impl NameScope {
  fn unavailable(&self) -> NameUnavailable {
    NameUnavailable {
      name: self.name.clone(),
      depth: self.depth,
    }
  }

  pub(crate) fn conflicts(
    &self,
    id: &str,
    name: Option<&str>,
    depth: u32,
    parent: Option<&str>,
  ) -> bool {
    id != self.id
      && name == Some(self.name.as_str())
      && depth == self.depth
      && (depth == 0 || (parent.is_some() && parent == self.parent_session_path.as_deref()))
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SavedSessionInfo {
  pub(crate) id: String,
  pub(crate) name: Option<String>,
  pub(crate) role: Option<SavedRole>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SavedRole {
  pub(crate) rlm_depth: u32,
  pub(crate) parent_session_path: Option<String>,
}

fn legacy_file(location: SessionLocation) -> Option<PathBuf> {
  match location {
    SessionLocation::Legacy(file) if file.is_file() => Some(file),
    SessionLocation::Legacy(_) | SessionLocation::Durable(_) => None,
  }
}

pub(crate) async fn read_saved_session(path: &Path, cx: &Context) -> Option<SavedSessionInfo> {
  let location = SessionLocation::from_path(path.to_path_buf());
  let storage_dir = location.storage_dir();
  let legacy = if let Some(file) = legacy_file(location) {
    tokio::task::spawn_blocking(move || read_session_info(&file))
      .await
      .ok()
      .flatten()
      .map(|info| SavedSessionInfo {
        id: info.id,
        name: info.name,
        role: Some(SavedRole {
          rlm_depth: info.rlm_depth,
          parent_session_path: info.parent_session_path,
        }),
      })
  } else {
    None
  };
  if !is_durable_storage(&storage_dir) {
    return legacy;
  }
  let durable = SessionLocation::Durable(storage_dir);
  let name = (read_session_document(&durable, &SESSION_META_DOC, (), cx).await).map_or_else(
    |error| {
      eprintln!(
        "eukhe-daemon: reading the session name of {} failed: {error}",
        durable.path().display()
      );
      None
    },
    |meta| meta.and_then(|meta| meta.name),
  );
  let id = durable
    .path()
    .file_name()
    .map_or_default(|name| name.to_string_lossy().into_owned());
  Some(SavedSessionInfo {
    id,
    name,
    role: legacy.and_then(|info| info.role),
  })
}

async fn acquire_offline_lease(
  storage_dir: &Path,
  agent_dir: &Path,
) -> anyhow::Result<crate::lease::SessionLease> {
  let (dir, agent_dir) = (storage_dir.to_path_buf(), agent_dir.to_path_buf());
  tokio::task::spawn_blocking(move || crate::lease::acquire_runtime_session_lease(&dir, &agent_dir))
    .await?
}

fn is_saved_session_path(path: &Path, agent_dir: &Path) -> bool {
  let Some(name) = path.file_name() else {
    return false;
  };
  let resolved = if let Ok(resolved) = std::fs::canonicalize(path) {
    resolved
  } else {
    match path.parent().map(std::fs::canonicalize) {
      Some(Ok(parent)) => parent.join(name),
      Some(Err(_)) | None => return false,
    }
  };
  [
    crate::paths::sessions_dir(agent_dir).ok(),
    Some(crate::context_tree_children::session_artifacts_dir(
      agent_dir,
    )),
  ]
  .into_iter()
  .flatten()
  .filter_map(|root| std::fs::canonicalize(root).ok())
  .any(|root| resolved != root && resolved.starts_with(&root))
}

fn saved_location(path: &Path, agent_dir: &Path) -> anyhow::Result<SessionLocation> {
  if !is_saved_session_path(path, agent_dir) {
    anyhow::bail!(
      "Session path is outside the sessions directory: {}",
      path.display()
    );
  }
  Ok(SessionLocation::from_path(path.to_path_buf()))
}

/// # Errors
pub(crate) async fn rename_saved_session_storage(
  path: &Path,
  name: &str,
  agent_dir: &Path,
  cx: &Context,
) -> anyhow::Result<()> {
  let location = saved_location(path, agent_dir)?;
  let storage_dir = location.storage_dir();
  let _lease = acquire_offline_lease(&storage_dir, agent_dir).await?;
  if !is_durable_storage(&storage_dir) {
    let Some(file) = legacy_file(location) else {
      return Err(::core::convert::Into::into(anyhow::anyhow!(
        "Session not found: {}",
        path.display()
      )));
    };
    import_legacy_session(&file, &storage_dir, cx).await?;
  }
  commit_offline_meta(&storage_dir, OfflineMetaChange::Rename(name), cx).await
}

const LEGACY_SIDECAR_EXTENSIONS: [&str; 2] = ["info-cache.json", "window-cache.json"];

pub(crate) async fn delete_saved_session_storage(
  path: &Path,
  agent_dir: &Path,
  after_removed: &(dyn Fn(&Path) + Sync),
) -> Value {
  (remove_saved_session(path, agent_dir, after_removed).await).map_or_else(
    |error| json!({ "ok": false, "error": error.to_string() }),
    |method| json!({ "ok": true, "method": method }),
  )
}

fn deletion_succeeded(result: &Value) -> bool {
  result.get("ok").and_then(Value::as_bool) == Some(true)
}

async fn remove_saved_session(
  path: &Path,
  agent_dir: &Path,
  after_removed: &(dyn Fn(&Path) + Sync),
) -> anyhow::Result<&'static str> {
  let location = saved_location(path, agent_dir)?;
  let storage_dir = location.storage_dir();
  let kernel_snapshots =
    eukhe_core::kernel::state_snapshot::session_snapshots_dir(agent_dir, &storage_dir);
  let lease = acquire_offline_lease(&storage_dir, agent_dir).await?;
  let (legacy, storage_present) = match location {
    SessionLocation::Durable(dir) => {
      let twin = dir.file_name().map(|name| {
        let mut name = name.to_os_string();
        name.push(".jsonl");
        dir.with_file_name(name)
      });
      (twin, dir.exists())
    }
    SessionLocation::Legacy(file) => (Some(file), is_durable_storage(&storage_dir)),
  };
  let mut sidecars = Vec::new();
  let mut targets = Vec::new();
  if let Some(legacy) = legacy {
    sidecars.extend(LEGACY_SIDECAR_EXTENSIONS.map(|extension| legacy.with_extension(extension)));
    if std::fs::symlink_metadata(&legacy).is_ok() {
      targets.push(legacy);
    }
  }
  if storage_present {
    targets.push(storage_dir);
  }
  let removed = tokio::task::spawn_blocking(move || remove_all(&sidecars, &targets)).await;
  drop(lease);
  let method = removed??;
  after_removed(path);
  remove_session_artifacts(path);
  if let Some(dir) = kernel_snapshots {
    if let Err(error) = ignore_missing(std::fs::remove_dir_all(&dir)) {
      tracing::warn!(
          %error,
          dir = %dir.display(),
          "the deleted session's kernel snapshots stay"
      );
    }
  }
  Ok(method)
}

fn ignore_missing(result: std::io::Result<()>) -> std::io::Result<()> {
  match result {
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
    removed => removed,
  }
}

fn remove_all(
  sidecars: &[PathBuf],
  targets: &[PathBuf],
) -> Result<&'static str, SavedSessionRemoveError> {
  if targets.is_empty() {
    return Err(SavedSessionRemoveError::Missing);
  }
  for sidecar in sidecars {
    ignore_missing(std::fs::remove_file(sidecar)).map_err(|source| {
      SavedSessionRemoveError::Remove {
        path: sidecar.clone(),
        source,
      }
    })?;
  }
  let mut method = "trash";
  for target in targets {
    let trashed = StdCommand::new("trash")
      .arg("--")
      .arg(target)
      .output()
      .is_ok_and(|output| output.status.success() || !target.exists());
    if trashed {
      continue;
    }
    method = "unlink";
    let removed = if target.is_dir() {
      let mut tombstone = std::ffi::OsString::from(".");
      tombstone.push(target.file_name().unwrap_or_default());
      tombstone.push(format!(".deleted-{}", uuid::Uuid::new_v4().simple()));
      let tombstone = target.with_file_name(tombstone);
      std::fs::rename(target, &tombstone)
        .and_then(|()| ignore_missing(std::fs::remove_dir_all(&tombstone)))
    } else {
      std::fs::remove_file(target)
    };
    removed.map_err(|source| SavedSessionRemoveError::Remove {
      path: target.clone(),
      source,
    })?;
  }
  Ok(method)
}

pub(crate) fn remove_session_artifacts(session_path: &Path) {
  let Some(stem) = session_path
    .file_stem()
    .and_then(|stem| stem.to_str())
    .filter(|stem| !stem.is_empty())
  else {
    return;
  };
  let Some(artifacts) = crate::scheduled_jobs::session_artifact_dir(session_path, stem) else {
    return;
  };
  let _ = std::fs::remove_dir_all(artifacts);
}

pub(crate) fn ledger_rename_by_child_path(
  agent_dir: &Path,
  sessions_dir: &Path,
  child_path: &str,
  name: &str,
) {
  let ledger = crate::rlm_ledger::RlmSpawnLedger::new(agent_dir, sessions_dir, |_| {});
  if let Err(error) = ledger.append_rename_by_child_path(child_path, name) {
    eprintln!("failed to append RLM ledger rename: {error:#}");
  }
}

pub(crate) enum SavedDeleteCapture {
  TopLevel,
  Child {
    usage: Option<crate::session_usage::SessionUsageSummary>,
    canonical_path: String,
  },
}

pub(crate) fn capture_saved_session_delete(
  session_path: &str,
  known_runtime_kind: Option<&str>,
) -> SavedDeleteCapture {
  let path = Path::new(session_path);
  let regular = path.is_file().then_some(path);
  let canonical_path = canonical_session_path(path).to_string_lossy().into_owned();
  let deleted_info = regular.and_then(read_session_info);
  let known_child = known_runtime_kind == Some("subagent")
    || deleted_info
      .as_ref()
      .is_some_and(|info| info.parent_session_path.is_some() || info.rlm_depth > 0);
  let positively_top_level =
    !known_child && (known_runtime_kind.is_some() || deleted_info.is_some());
  if positively_top_level {
    return SavedDeleteCapture::TopLevel;
  }
  let usage = regular.and_then(crate::session_usage::read_own_usage_summary);
  SavedDeleteCapture::Child {
    usage,
    canonical_path,
  }
}

pub(crate) fn tombstone_saved_session_delete_captured(
  agent_dir: &Path,
  sessions_dir: &Path,
  capture: &SavedDeleteCapture,
) -> usize {
  let SavedDeleteCapture::Child {
    usage,
    canonical_path,
  } = capture
  else {
    return 0;
  };
  let ledger = crate::rlm_ledger::RlmSpawnLedger::new(agent_dir, sessions_dir, |_| {});
  match ledger.tombstone_child_path_with_usage(
    canonical_path,
    crate::rlm_ledger::RlmLedgerDeleteReason::User,
    usage.as_ref(),
  ) {
    Ok(edges) => {
      if usage.is_some() {
        edges.len()
      } else {
        0
      }
    }
    Err(error) => {
      eprintln!("failed to append RLM ledger delete tombstone: {error:#}");
      0
    }
  }
}

impl Supervisor {
  async fn family_name_conflicts(&self, scope: &NameScope) -> bool {
    let sessions_dir = self.sessions_dir_path();
    let mut conflict = {
      let roster = self
        .roster
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
      roster.entries().iter().any(|entry| {
        let summary = &entry.summary;
        scope.conflicts(
          summary
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default(),
          summary.get("sessionName").and_then(Value::as_str),
          summary.get("rlmDepth").and_then(Value::as_u64).unwrap_or(0) as u32,
          summary.get("parentSessionPath").and_then(Value::as_str),
        )
      })
    };
    if let Some(dir) = sessions_dir {
      for listing in list_sessions(&dir, &BACKGROUND_CONTEXT).await {
        let Some(info) = read_saved_session(listing.location.path(), &BACKGROUND_CONTEXT).await
        else {
          continue;
        };
        let root = info
          .role
          .is_none_or(|role| role.rlm_depth == 0 && role.parent_session_path.is_none());
        conflict |= root && scope.conflicts(&info.id, info.name.as_deref(), 0, None);
      }
    }
    conflict
  }

  fn sessions_dir_path(&self) -> Option<PathBuf> {
    crate::paths::sessions_dir(&self.options.agent_dir).ok()
  }

  async fn saved_session_name_scope(
    &self,
    session_path: &str,
    name: String,
  ) -> Result<NameScope, SessionNotFound> {
    let canonical = canonical_session_path(Path::new(session_path))
      .to_string_lossy()
      .to_string();
    let roster_row = {
      let roster = self
        .roster
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
      roster
        .by_session_file(&canonical)
        .map(|entry| name_scope_from_summary(&entry.summary, name.clone()))
    };
    if let Some(scope) = roster_row {
      return Ok(scope);
    }
    let Some(info) = read_saved_session(Path::new(session_path), &BACKGROUND_CONTEXT).await else {
      return Err(::core::convert::Into::into(SessionNotFound {
        path: session_path.to_owned(),
      }));
    };
    let role = info.role.unwrap_or(SavedRole {
      rlm_depth: 0,
      parent_session_path: None,
    });
    Ok(NameScope {
      id: info.id,
      name,
      depth: role.rlm_depth,
      parent_session_id: None,
      parent_session_path: role.parent_session_path,
    })
  }

  pub(crate) async fn handle_rename_saved_session(
    self: &Arc<Self>,
    command: &DaemonCommand,
    client_id: &str,
    attached: &Arc<crate::supervisor::subscribers::ClientSubscriptions>,
    command_id: &str,
    type_name: &str,
  ) -> (Vec<Value>, bool) {
    let reply = CatalogReply {
      command_id,
      type_name,
    };
    let DaemonCommand::RenameSavedSession {
      active_session_id,
      session_path,
      name,
      ..
    } = command
    else {
      return reply.failure("invalid command");
    };
    let scope = match self
      .saved_session_name_scope(session_path, name.trim().to_string())
      .await
    {
      Ok(scope) => scope,
      Err(error) => return reply.failure(&error.to_string()),
    };
    self
      .with_session_name_reservation(&scope, async {
        if active_session_id.is_none() {
          if let Err(error) = rename_saved_session_storage(
            Path::new(session_path),
            &scope.name,
            &self.options.agent_dir,
            &BACKGROUND_CONTEXT,
          )
          .await
          {
            return reply.failure(&error.to_string());
          }
          if let Some(sessions_dir) = self.sessions_dir_path() {
            ledger_rename_by_child_path(
              &self.options.agent_dir,
              &sessions_dir,
              session_path,
              &scope.name,
            );
          }
          self.rewrite_roster_session_name(session_path, &scope.name);
          self.invalidate_passive_catalog();
          return reply.success(None);
        }
        self
          .route_client_command(command, client_id, attached, command_id, type_name, None)
          .await
      })
      .await
      .unwrap_or_else(|error| reply.failure(&error.to_string()))
  }

  pub(crate) async fn with_session_name_reservation<T>(
    &self,
    scope: &NameScope,
    action: impl std::future::Future<Output = T>,
  ) -> Result<T, NameUnavailable> {
    let key = reservation_key(scope);
    let reserved = {
      let mut pending = self
        .pending_session_names
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
      pending.insert(key.clone())
    };
    if !reserved {
      return Err(scope.unavailable());
    }
    let output = if self.family_name_conflicts(scope).await {
      Err(scope.unavailable())
    } else {
      Ok(action.await)
    };
    self
      .pending_session_names
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .remove(&key);
    output
  }

  pub(crate) fn live_session_name_scope(
    &self,
    active_session_id: &str,
    name: String,
  ) -> Result<NameScope, crate::ownership::UnknownActiveSession> {
    let scope = {
      let roster = self
        .roster
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
      roster
        .by_active_session_id(active_session_id)
        .map(|entry| name_scope_from_summary(&entry.summary, name))
    };
    scope.ok_or_else(|| crate::ownership::UnknownActiveSession {
      selector: active_session_id.to_owned(),
    })
  }

  fn rewrite_roster_session_name(&self, session_path: &str, name: &str) {
    let canonical = canonical_session_path(Path::new(session_path))
      .to_string_lossy()
      .to_string();
    let changed = {
      let mut roster = self
        .roster
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
      let Some(entry) = roster.by_session_file(&canonical).cloned() else {
        return;
      };
      let mut summary = entry.summary;
      summary["sessionName"] = json!(name);
      roster.write_summary(
        summary,
        entry.worker_id.as_deref(),
        entry.status_label.as_deref(),
      )
    };
    self.push_roster_update(vec![changed], Vec::new());
  }

  pub(crate) async fn handle_delete_saved_session(
    self: &Arc<Self>,
    command: &DaemonCommand,
    client_id: &str,
    command_id: &str,
    type_name: &str,
  ) -> (Vec<Value>, bool) {
    let reply = CatalogReply {
      command_id,
      type_name,
    };
    let DaemonCommand::DeleteSavedSession { session_path, .. } = command else {
      return reply.failure("invalid command");
    };
    let canonical = canonical_session_path(Path::new(session_path))
      .to_string_lossy()
      .to_string();
    let roster_entry = {
      let roster = self
        .roster
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
      roster.by_session_file(&canonical).cloned()
    };
    if roster_entry
      .as_ref()
      .is_some_and(|entry| has_active_session(&entry.summary))
    {
      return reply.failure(ACTIVE_DELETE_ERROR);
    }
    if let Some(owner) = self.registry.find_by_session_file(session_path).await {
      let owner_id = {
        let descriptor = owner.descriptor.lock().await;
        descriptor.owner_client_id.clone()
      };
      if owner_id.is_some_and(|owner| owner != client_id) {
        return reply.failure(&format!("Unknown active session: {session_path}"));
      }
      if self.is_live_connected_worker(&owner).await {
        let mut response = self
          .forward_with_catalog_timeout(&owner, command, client_id)
          .await;
        response.id = Some(command_id.to_string());
        if response.data.as_ref().is_some_and(deletion_succeeded) {
          self.session_bindings.forget_file(&canonical);
        }
        return local_reply(&response);
      }
      return reply.failure("Session worker is recovering; retry the delete once it is reachable");
    }
    let sessions_dir = self.sessions_dir_path();
    let capture = capture_saved_session_delete(
      session_path,
      roster_entry
        .as_ref()
        .and_then(|entry| entry.summary.get("runtimeKind"))
        .and_then(Value::as_str),
    );
    let result =
      delete_saved_session_storage(Path::new(session_path), &self.options.agent_dir, &|_| {}).await;
    if deletion_succeeded(&result) {
      self.invalidate_passive_catalog();
      tombstone_saved_session_delete_captured(
        &self.options.agent_dir,
        sessions_dir.as_deref().unwrap_or(&self.options.agent_dir),
        &capture,
      );
      self.session_bindings.forget_file(&canonical);
      let changed = self.refresh_deleted_descendant_usage().await;
      let removed_ids = match roster_entry {
        Some(entry) => {
          let agent_id = entry.agent_id;
          self
            .roster
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .delete(&agent_id);
          vec![agent_id]
        }
        None => Vec::new(),
      };
      self.push_roster_update(changed, removed_ids);
    }
    reply.success(Some(result))
  }

  pub(crate) async fn handle_list_agent_peers(
    self: &Arc<Self>,
    worker_token: &str,
    scope: Option<eukhe_types::daemon::AgentPeerScope>,
    command_id: &str,
    type_name: &str,
  ) -> (Vec<Value>, bool) {
    let reply = CatalogReply {
      command_id,
      type_name,
    };
    let Some(requester) = self.registry.find_by_token(worker_token).await else {
      return reply.failure("Worker authentication failed");
    };
    let peers = if scope == Some(eukhe_types::daemon::AgentPeerScope::Roster) {
      let mut peers: Vec<Value> = {
        let roster = self
          .roster
          .lock()
          .unwrap_or_else(std::sync::PoisonError::into_inner);
        roster.entries().iter().map(roster_peer_summary).collect()
      };
      peers.extend(self.headless_parents.rows().iter().map(|row| {
        let mut peer = agent_peer_summary(row);
        peer["id"] = row["id"].clone();
        peer["agentId"] = row["id"].clone();
        peer
      }));
      peers
    } else {
      self.live_peers(&requester.worker_id).await
    };
    reply.success(Some(json!({ "peers": peers })))
  }

  async fn live_peers(&self, requester_id: &str) -> Vec<Value> {
    let mut peers = Vec::new();
    for resident in self.registry.list().await {
      if resident.worker_id == requester_id || !self.is_live_connected_worker(&resident).await {
        continue;
      }
      let root_active_session_id = {
        let descriptor = resident.descriptor.lock().await;
        descriptor.root_active_session_id.clone()
      };
      if root_active_session_id.is_empty() {
        continue;
      }
      let peer = {
        let roster = self
          .roster
          .lock()
          .unwrap_or_else(std::sync::PoisonError::into_inner);
        roster
          .by_active_session_id(&root_active_session_id)
          .map(|entry| agent_peer_summary(&entry.summary))
      };
      peers.extend(peer);
    }
    peers
  }
}

fn has_active_session(summary: &Value) -> bool {
  summary
    .get("activeSessionId")
    .and_then(Value::as_str)
    .is_some_and(|id| !id.is_empty())
}

fn roster_peer_summary(entry: &eukhe_types::daemon::agent_roster::AgentRosterEntry) -> Value {
  let summary = &entry.summary;
  let mut peer = agent_peer_summary(summary);
  if !has_active_session(summary) {
    if let Some(object) = peer.as_object_mut() {
      object.remove("activeSessionId");
    }
  }
  peer["id"] = summary.get("id").cloned().unwrap_or(Value::Null);
  peer["agentId"] = json!(entry.agent_id);
  peer["status"] = json!(entry.status);
  for key in ["note", "rlmChildId"] {
    if let Some(value) = summary.get(key).filter(|value| !value.is_null()) {
      peer[key] = value.clone();
    }
  }
  peer
}

fn agent_peer_summary(summary: &Value) -> Value {
  let mut peer = json!({
      "activeSessionId": summary
          .get("activeSessionId")
          .and_then(Value::as_str)
          .or_else(|| summary.get("id").and_then(Value::as_str))
          .unwrap_or_default(),
      "sessionId": summary
          .get("sessionId")
          .and_then(Value::as_str)
          .unwrap_or_default(),
      "runtimeKind": summary
          .get("runtimeKind")
          .and_then(Value::as_str)
          .unwrap_or("top-level"),
      "cwd": summary.get("cwd").and_then(Value::as_str).unwrap_or_default(),
      "isStreaming": summary
          .get("isStreaming")
          .and_then(Value::as_bool)
          .unwrap_or(false),
      "unfinishedActionCount": summary
          .get("unfinishedActionCount")
          .and_then(Value::as_u64)
          .unwrap_or(0),
  });
  if let Some(name) = summary.get("sessionName").and_then(Value::as_str) {
    peer["sessionName"] = json!(name);
  }
  for key in [
    "parentActiveSessionId",
    "parentSessionId",
    "parentSessionPath",
  ] {
    if let Some(value) = summary.get(key).filter(|value| !value.is_null()) {
      peer[key] = value.clone();
    }
  }
  if let Some(file) = summary.get("sessionFile").and_then(Value::as_str) {
    peer["sessionPath"] = json!(file);
  }
  if let Some(depth) = summary.get("rlmDepth").and_then(Value::as_u64) {
    peer["rlmDepth"] = json!(depth);
  }
  peer["status"] = json!(summary
    .get("rosterStatus")
    .and_then(Value::as_str)
    .unwrap_or("idle"));
  if let Some(child_id) = summary.get("rlmChildId").and_then(Value::as_str) {
    peer["rlmChildId"] = json!(child_id);
  }
  peer
}

fn is_own_session(hosted: Option<&crate::worker::HostedSession>, session_path: &Path) -> bool {
  let Some(own) = hosted.and_then(crate::worker::HostedSession::storage_dir) else {
    return false;
  };
  if session_path.as_os_str().is_empty() {
    return false;
  }
  let target = SessionLocation::from_path(session_path.to_path_buf()).storage_dir();
  canonical_session_path(&target) == canonical_session_path(own)
}

impl Worker {
  pub(crate) async fn handle_rename_saved_session(&self, payload: &Value) -> CommandResult {
    self.ready()?;
    let name = payload
      .get("name")
      .and_then(Value::as_str)
      .unwrap_or_default()
      .trim();
    if name.is_empty() {
      return Err(anyhow::Error::msg("Session name cannot be empty"));
    }
    let session_path = payload
      .get("sessionPath")
      .and_then(Value::as_str)
      .unwrap_or_default();
    let path = Path::new(session_path);
    if is_own_session(self.session.get().as_deref(), path) {
      let hosted = self.ready_session()?;
      let summary = self.rename_session(&hosted, name, "").await?;
      return Ok(Some(serde_json::to_value(summary)?));
    }
    if read_saved_session(path, &BACKGROUND_CONTEXT)
      .await
      .is_none()
    {
      return Err(anyhow::anyhow!("Session not found: {session_path}"));
    }
    rename_saved_session_storage(path, name, &self.config.agent_dir, &BACKGROUND_CONTEXT).await?;
    Ok(None)
  }

  pub(crate) async fn handle_delete_saved_session(&self, payload: &Value) -> CommandResult {
    self.ready()?;
    let session_path = payload
      .get("sessionPath")
      .and_then(Value::as_str)
      .unwrap_or_default();
    let path = Path::new(session_path);
    if is_own_session(self.session.get().as_deref(), path) {
      return Err(anyhow::Error::msg(ACTIVE_DELETE_ERROR));
    }
    let sessions_dir = crate::paths::sessions_dir(&self.config.agent_dir)
      .unwrap_or_else(|_| self.config.agent_dir.join("sessions"));
    let capture = capture_saved_session_delete(session_path, None);
    let result = delete_saved_session_storage(path, &self.config.agent_dir, &|deleted| {
      self.cancel_deleted_session_jobs(deleted);
    })
    .await;
    if deletion_succeeded(&result) {
      let _captured =
        tombstone_saved_session_delete_captured(&self.config.agent_dir, &sessions_dir, &capture);
      self.scheduled.wake().await;
    }
    Ok(Some(result))
  }
}

#[cfg(test)]
#[path = "saved_session_commands_durable_saved_session_tests_tests.rs"]
mod durable_saved_session_tests;

#[cfg(test)]
#[path = "saved_session_commands_tombstone_usage_tests_tests.rs"]
mod tombstone_usage_tests;
