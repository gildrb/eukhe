use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use eukhe_types::daemon::{
  DaemonWorkerDescriptor, DaemonWorkerLifecycle, DurableDaemonCreateCommand,
};

pub const SUPERVISOR_CONFIG_FILE_NAME: &str = "supervisor-config";

pub type WorkerLifecycle = DaemonWorkerLifecycle;
pub type WorkerDescriptor = DaemonWorkerDescriptor;

pub fn durable_create_command(payload: &Value) -> DurableDaemonCreateCommand {
  let mut rest = serde_json::Map::new();
  if let Some(object) = payload.as_object() {
    for (key, value) in object {
      if key == "type" || key == "sessionPath" || key == "noSession" {
        continue;
      }
      rest.insert(key.clone(), value.clone());
    }
  }
  DurableDaemonCreateCommand {
    session_path: payload
      .get("sessionPath")
      .and_then(Value::as_str)
      .map(str::to_string),
    no_session: payload.get("noSession").and_then(Value::as_bool),
    rest,
  }
}

pub fn worker_launch_env(
  agent_dir: &Path,
  supervisor_socket: &str,
  instance_id: &str,
  cwd: &Path,
  descriptor: &DaemonWorkerDescriptor,
) -> std::collections::BTreeMap<String, String> {
  let cwd = cwd.to_string_lossy().into_owned();
  let script = descriptor
    .create_command
    .rest
    .get("script")
    .and_then(Value::as_str)
    .map(str::to_string);
  let mut env = std::collections::BTreeMap::from([
    (crate::worker::WORKER_ROLE_ENV.to_string(), "1".to_string()),
    (
      crate::worker::WORKER_TOKEN_ENV.to_string(),
      descriptor.authentication_token.clone(),
    ),
    (
      crate::worker::WORKER_INSTANCE_ID_ENV.to_string(),
      instance_id.to_string(),
    ),
    (
      crate::worker::WORKER_ACTIVE_SESSION_ID_ENV.to_string(),
      descriptor.root_active_session_id.clone(),
    ),
    (
      crate::lease::SESSION_LEASE_OWNER_ID_ENV.to_string(),
      descriptor.root_active_session_id.clone(),
    ),
    (
      crate::worker::WORKER_SUPERVISOR_SOCKET_ENV.to_string(),
      supervisor_socket.to_string(),
    ),
    (
      crate::worker::WORKER_SOCKET_ENV.to_string(),
      descriptor.socket_path.clone(),
    ),
    (
      crate::worker::WORKER_RECOVERY_JOURNAL_ENV.to_string(),
      descriptor.recovery_journal_path.clone(),
    ),
    (crate::worker::WORKER_CWD_ENV.to_string(), cwd),
    (
      crate::paths::AGENT_DIR_ENV.to_string(),
      agent_dir.to_string_lossy().to_string(),
    ),
  ]);
  if let Some(script) = script {
    env.insert(crate::worker::WORKER_SCRIPT_ENV.to_string(), script);
  }
  if let Some(dir) = &descriptor.session_dir {
    env.insert(crate::paths::SESSION_DIR_ENV.to_string(), dir.clone());
  }
  env
}

/// # Panics
#[must_use]
pub fn create_command_payload(durable: &DurableDaemonCreateCommand) -> Value {
  let mut payload = json!({ "type": "create" });
  let object = payload.as_object_mut().expect("object literal");
  if let Some(session_path) = &durable.session_path {
    object.insert("sessionPath".into(), json!(session_path));
  }
  if let Some(no_session) = durable.no_session {
    object.insert("noSession".into(), json!(no_session));
  }
  for (key, value) in &durable.rest {
    object.insert(key.clone(), value.clone());
  }
  payload
}

/// # Errors
pub fn validate_descriptor(
  descriptor: &WorkerDescriptor,
  supervisor_socket_path: &Path,
) -> Result<()> {
  {
    if descriptor.version != 2 {
      return Err(anyhow!(
        "unsupported worker descriptor version {}",
        descriptor.version
      ));
    }
    if normalize_path(&descriptor.supervisor_socket_path)
      != normalize_path(&supervisor_socket_path.to_string_lossy())
    {
      return Err(anyhow!(
        "worker descriptor belongs to another supervisor socket"
      ));
    }
    if descriptor.worker_id.is_empty()
      || descriptor.pid == 0
      || descriptor.socket_path.is_empty()
      || descriptor.authentication_token.is_empty()
      || descriptor.root_active_session_id.is_empty()
    {
      return Err(anyhow!("worker descriptor is missing required fields"));
    }
    Ok(())
  }
}

fn normalize_path(value: &str) -> String {
  std::path::Path::new(value)
    .to_string_lossy()
    .trim_end_matches('/')
    .to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedSupervisorConfig {
  pub version: u32,
  pub socket_path: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub default_session_dir: Option<String>,
}

#[must_use]
pub fn descriptor_dir(agent_dir: &Path, socket_path: &Path) -> PathBuf {
  agent_dir
    .join("daemon-workers")
    .join(crate::paths::hash_key(&socket_path.to_string_lossy(), 12))
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum TempSync {
  Synced,
  Unsynced,
}

/// # Errors
pub fn write_file_atomic(path: &Path, content: &str) -> Result<()> {
  write_file_atomic_at(path, content, TempSync::Synced)
}

/// # Errors
pub(crate) fn write_file_atomic_unsynced(path: &Path, content: &str) -> Result<()> {
  write_file_atomic_at(path, content, TempSync::Unsynced)
}

fn write_file_atomic_at(path: &Path, content: &str, sync: TempSync) -> Result<()> {
  if let Some(parent) = path.parent() {
    std::fs::create_dir_all(parent)
      .with_context(|| format!("create the dir {}", parent.display()))?;
  }
  let temp = path.with_extension(format!("tmp-{}", std::process::id()));
  {
    let file =
      std::fs::File::create(&temp).with_context(|| format!("create {}", temp.display()))?;
    let mut writer = std::io::BufWriter::new(file);
    writer
      .write_all(content.as_bytes())
      .and_then(|()| writer.flush())
      .and_then(|()| match sync {
        TempSync::Synced => writer.get_ref().sync_all(),
        TempSync::Unsynced => Ok(()),
      })
      .with_context(|| format!("write {}", temp.display()))?;
  }
  let _ = eukhe_core::platform::perms::restrict_file(&temp);
  std::fs::rename(&temp, path).with_context(|| format!("persist {}", path.display()))?;
  #[cfg(test)]
  atomic_write_probe::record(path, sync);
  Ok(())
}

#[cfg(test)]
pub(crate) mod atomic_write_probe {
  use super::{PathBuf, TempSync};
  use std::sync::Mutex;

  static RECORDED: Mutex<Vec<(PathBuf, TempSync)>> = Mutex::new(Vec::new());

  pub(crate) fn record(path: &std::path::Path, sync: TempSync) {
    RECORDED
      .lock()
      .expect("atomic write probe")
      .push((path.to_path_buf(), sync));
  }

  pub(crate) fn take_under(root: &std::path::Path) -> Vec<(PathBuf, TempSync)> {
    let mut recorded = RECORDED.lock().expect("atomic write probe");
    let (under, rest): (Vec<_>, Vec<_>) = recorded
      .drain(..)
      .partition(|(path, _)| path.starts_with(root));
    *recorded = rest;
    under
  }
}

/// # Errors
pub fn persist_worker(path: &Path, descriptor: &WorkerDescriptor) -> Result<()> {
  persist_worker_at(path, descriptor, TempSync::Synced)
}

/// # Errors
pub(crate) fn persist_worker_at(
  path: &Path,
  descriptor: &WorkerDescriptor,
  sync: TempSync,
) -> Result<()> {
  let mut descriptor = descriptor.clone();
  descriptor.updated_at = crate::util::now_iso();
  let content = serde_json::to_string_pretty(&descriptor)?;
  write_file_atomic_at(path, &content, sync)
}

pub(crate) fn identity_pending_path(descriptor_path: &Path) -> PathBuf {
  descriptor_path.with_extension("identity-pending")
}

/// # Errors
pub(crate) fn write_identity_pending(
  descriptor_path: &Path,
  session_id: &str,
  session_file: &str,
  moved_at: &str,
) -> Result<()> {
  let record = serde_json::json!({
      "sessionId": session_id,
      "sessionFile": session_file,
      "movedAt": moved_at,
  });
  write_file_atomic(
    &identity_pending_path(descriptor_path),
    &serde_json::to_string(&record)?,
  )
}

#[must_use]
pub(crate) fn read_identity_pending(descriptor_path: &Path) -> Option<(String, String, String)> {
  let content = std::fs::read_to_string(identity_pending_path(descriptor_path)).ok()?;
  let record: serde_json::Value = serde_json::from_str(&content).ok()?;
  let session_id = record.get("sessionId").and_then(Value::as_str)?;
  let session_file = record.get("sessionFile").and_then(Value::as_str)?;
  let moved_at = record.get("movedAt").and_then(Value::as_str)?;
  Some((
    session_id.to_string(),
    session_file.to_string(),
    moved_at.to_string(),
  ))
}

/// # Errors
pub(crate) fn clear_identity_pending(descriptor_path: &Path) -> Result<()> {
  match std::fs::remove_file(identity_pending_path(descriptor_path)) {
    Ok(()) => Ok(()),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
    Err(error) => Err(anyhow!("remove the identity-pending record: {error}")),
  }
}

#[must_use]
pub fn load_descriptors(
  dir: &Path,
  supervisor_socket_path: &Path,
) -> Vec<(PathBuf, WorkerDescriptor)> {
  let Ok(entries) = std::fs::read_dir(dir) else {
    return Vec::new();
  };
  let mut loaded = Vec::new();
  for entry in entries.flatten() {
    let path = entry.path();
    if path.file_name().and_then(|n| n.to_str()) == Some(SUPERVISOR_CONFIG_FILE_NAME) {
      continue;
    }
    if path.extension().and_then(|e| e.to_str()) != Some("json") {
      continue;
    }
    let Ok(content) = std::fs::read_to_string(&path) else {
      continue;
    };
    let Ok(descriptor) = serde_json::from_str::<WorkerDescriptor>(&content) else {
      continue;
    };
    if validate_descriptor(&descriptor, supervisor_socket_path).is_err() {
      continue;
    }
    loaded.push((path, descriptor));
  }
  loaded
}

#[must_use]
pub fn load_supervisor_config(
  path: &Path,
  socket_path: &Path,
) -> Option<PersistedSupervisorConfig> {
  let content = std::fs::read_to_string(path).ok()?;
  let config: PersistedSupervisorConfig = serde_json::from_str(&content).ok()?;
  if config.version != 1
    || normalize_path(&config.socket_path) != normalize_path(&socket_path.to_string_lossy())
  {
    return None;
  }
  Some(config)
}

/// # Errors
pub fn persist_supervisor_config(path: &Path, config: &PersistedSupervisorConfig) -> Result<()> {
  write_file_atomic_unsynced(path, &serde_json::to_string_pretty(config)?)
}

use std::io::Write as _;

#[cfg(test)]
#[path = "descriptor_tests.rs"]
mod tests;
