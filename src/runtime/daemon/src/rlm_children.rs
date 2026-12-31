use serde_json::Map;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use eukhe_types::daemon::{DaemonCommand, DaemonSessionLifecycle};
use serde_json::{json, Value};

use crate::rlm_child_model::{
  assert_thinking_supported, resolve_child_model_from_settings, UnpinnedChildModel,
};
use crate::supervisor_link::SupervisorLink;
use crate::util::now_ms;

pub const DEFAULT_RLM_MAX_DEPTH: u32 = 3;

#[must_use]
pub fn configured_rlm_max_depth(
  settings: &eukhe_core::resources::settings::SettingsManager,
) -> u32 {
  settings
    .get_rlm_max_depth()
    .map_or(DEFAULT_RLM_MAX_DEPTH, |depth| {
      u32::try_from(depth).unwrap_or(u32::MAX)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChildCloseReason {
  Killed,
  Shutdown,
  Replaced,
}

impl ChildCloseReason {
  pub(crate) fn wire_marker(self) -> Option<&'static str> {
    match self {
      Self::Killed => None,
      Self::Shutdown => Some("shutdown"),
      Self::Replaced => Some("replaced"),
    }
  }

  pub(crate) fn from_payload(payload: &Value) -> Self {
    match payload.get("rlmCloseReason").and_then(Value::as_str) {
      Some("shutdown") => Self::Shutdown,
      Some("replaced") => Self::Replaced,
      Some(_) | None => Self::Killed,
    }
  }
}

const WATCH_SETTLE_GRACE_MS: u64 = 250;
const CREATE_TIMEOUT_MS: u64 = 120_000;
const PROMPT_TIMEOUT_MS: u64 = 30_000;
const STATE_TIMEOUT_MS: u64 = 30_000;
const RENAME_TIMEOUT_MS: u64 = 30_000;
const IDLE_WAIT_GRACE_MS: u64 = 5_000;
const RUNTIME_METADATA_PROMPT_MAX: usize = 4096;

#[derive(Debug, Clone, Default)]
pub struct ParentIdentity {
  pub rlm_depth: u32,
  pub rlm_max_depth: u32,
  pub model: Option<String>,
  pub cwd: Option<String>,
  pub session_id: Option<String>,
  pub session_file: Option<String>,
  pub thinking: Option<String>,
  pub child_script: Option<String>,
}

impl ParentIdentity {
  #[must_use]
  pub fn with_default_depth() -> Self {
    Self {
      rlm_max_depth: DEFAULT_RLM_MAX_DEPTH,
      ..Default::default()
    }
  }

  /// # Errors
  pub(crate) fn working_dir(&self) -> Result<&str, crate::workspace::session_cwd::CwdError> {
    self
      .cwd
      .as_deref()
      .ok_or(crate::workspace::session_cwd::CwdError::Missing)
  }
}

#[derive(Debug, Clone)]
pub struct RlmChildIdentity {
  pub rlm_child_id: String,
  pub active_session_id: String,
  pub session_id: Option<String>,
  pub session_name: String,
}

pub(crate) fn durable_child_selector(session_id: Option<&str>, rlm_child_id: &str) -> String {
  session_id.unwrap_or(rlm_child_id).to_string()
}

pub struct SupervisorChildSessions {
  inner: Arc<SupervisorChildSessionsInner>,
}

pub type DeleteNotifier = std::sync::Arc<dyn Fn(&str) + Send + Sync>;

pub type ParentModelSource =
  std::sync::Arc<dyn Fn() -> futures::future::BoxFuture<'static, Option<String>> + Send + Sync>;

pub type ParentNameSource = std::sync::Arc<dyn Fn() -> Option<String> + Send + Sync>;

pub type ParentCvarFamilySource =
  std::sync::Arc<dyn Fn() -> Vec<eukhe_core::resources::settings::cvar::AgentLayer> + Send + Sync>;

pub type DurableChildrenSource = std::sync::Arc<
  dyn Fn() -> futures::future::BoxFuture<'static, Result<Vec<RlmChildIdentity>>> + Send + Sync,
>;

/// # Errors
pub async fn durable_child_identities(
  harness: &eukhe_durable::harness::Harness,
  conversation: eukhe_durable::types::ConversationId,
  cx: &eukhe_chord::context::Context,
) -> Result<Vec<RlmChildIdentity>> {
  let records =
    eukhe_core::orchestration::children::list_children(harness, conversation, cx).await?;
  Ok(
    records
      .into_iter()
      .filter_map(|record| {
        let entry = record.entry;
        let active_session_id = entry
          .active_session_id
          .or_else(|| entry.session_id.clone())?;
        Some(RlmChildIdentity {
          rlm_child_id: entry.rlm_child_id,
          active_session_id,
          session_id: entry.session_id,
          session_name: entry.session_name,
        })
      })
      .collect(),
  )
}

struct SupervisorChildSessionsInner {
  link: Arc<SupervisorLink>,
  agent_dir: PathBuf,
  parent_active_session_id: String,
  identity: std::sync::Mutex<ParentIdentity>,
  delete_notifier: std::sync::Mutex<Option<DeleteNotifier>>,
  durable_calls: std::sync::Mutex<durable_host::DurableCalls>,
  watch_gate: tokio::sync::Mutex<()>,
  parent_model: std::sync::Mutex<Option<ParentModelSource>>,
  parent_name: std::sync::Mutex<Option<ParentNameSource>>,
  parent_cvar_family: std::sync::Mutex<Option<ParentCvarFamilySource>>,
  durable_children: std::sync::Mutex<Option<DurableChildrenSource>>,
}

impl Clone for SupervisorChildSessions {
  fn clone(&self) -> Self {
    Self {
      inner: Arc::clone(&self.inner),
    }
  }
}

impl SupervisorChildSessions {
  #[must_use]
  pub fn new(
    link: Arc<SupervisorLink>,
    agent_dir: PathBuf,
    parent_active_session_id: String,
  ) -> Self {
    Self {
      inner: Arc::new(SupervisorChildSessionsInner {
        link,
        agent_dir,
        parent_active_session_id,
        identity: std::sync::Mutex::new(ParentIdentity::with_default_depth()),
        durable_calls: std::sync::Mutex::new(durable_host::DurableCalls::default()),
        watch_gate: tokio::sync::Mutex::new(()),
        parent_model: std::sync::Mutex::new(None),
        parent_name: std::sync::Mutex::new(None),
        parent_cvar_family: std::sync::Mutex::new(None),
        delete_notifier: std::sync::Mutex::new(None),
        durable_children: std::sync::Mutex::new(None),
      }),
    }
  }

  /// # Panics
  pub fn set_delete_notifier(&self, notifier: DeleteNotifier) {
    *self
      .inner
      .delete_notifier
      .lock()
      .expect("delete notifier lock") = Some(notifier);
  }

  /// # Panics
  pub fn set_identity(&self, identity: ParentIdentity) {
    *self.inner.identity.lock().expect("identity lock") = identity;
  }

  pub fn set_parent_model_source(&self, source: ParentModelSource) {
    *self
      .inner
      .parent_model
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(source);
  }

  pub fn set_parent_name_source(&self, source: ParentNameSource) {
    *self
      .inner
      .parent_name
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(source);
  }

  pub fn set_parent_cvar_family_source(&self, source: ParentCvarFamilySource) {
    *self
      .inner
      .parent_cvar_family
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(source);
  }

  pub fn set_durable_children_source(&self, source: DurableChildrenSource) {
    *self
      .inner
      .durable_children
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(source);
  }

  /// # Panics
  #[must_use]
  pub fn rlm_max_depth(&self) -> u32 {
    self
      .inner
      .identity
      .lock()
      .expect("identity lock")
      .rlm_max_depth
  }

  /// # Errors
  pub async fn family_child_identities(&self) -> Result<Vec<RlmChildIdentity>> {
    let source = self
      .inner
      .durable_children
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .clone();
    if let Some(source) = source {
      source().await
    } else {
      Ok(Vec::new())
    }
  }

  /// # Panics
  pub fn set_model(&self, model: String) {
    self.inner.identity.lock().expect("identity lock").model = Some(model);
  }

  /// # Panics
  pub fn set_rlm_max_depth(&self, max_depth: u32) {
    self
      .inner
      .identity
      .lock()
      .expect("identity lock")
      .rlm_max_depth = max_depth;
  }
}

impl SupervisorChildSessionsInner {
  async fn command(&self, command: &DaemonCommand, timeout_ms: u64) -> Result<Value> {
    let wire = serde_json::to_value(command).context("serialize supervisor link command")?;
    self
      .link
      .request_success(wire, Duration::from_millis(timeout_ms))
      .await
  }

  fn child_session_dir(&self, child_id: &str, identity: &ParentIdentity) -> Result<PathBuf> {
    let base = self.child_session_path(child_id, identity);
    eukhe_platform::perms::create_dir_all_private(&base)
      .with_context(|| format!("create RLM child session dir {}", base.display()))?;
    Ok(base)
  }

  fn child_session_path(&self, child_id: &str, identity: &ParentIdentity) -> PathBuf {
    match &identity.session_id {
      Some(session_id) => self
        .agent_dir
        .join("session-artifacts")
        .join(session_id)
        .join(child_id),
      None => std::env::temp_dir().join(format!("eukhe-rlm-{child_id}")),
    }
  }

  fn workspace_root(&self, child_id: &str, identity: &ParentIdentity) -> Result<PathBuf> {
    let work_root = eukhe_platform::dirs::work_root_of(&self.agent_dir).with_context(|| {
      format!(
        "the agent dir {} has no work root",
        self.agent_dir.display()
      )
    })?;
    let (parent, legacy) = if let Some(session_id) = &identity.session_id {
      (
        work_root.join(WORKSPACES_DIR).join(session_id),
        self.agent_dir.join(WORKSPACES_DIR).join(session_id),
      )
    } else {
      (
        work_root.join(WORKSPACES_DIR).join(EPHEMERAL_PARENT),
        std::env::temp_dir().join("eukhe-rlm-workspaces"),
      )
    };
    eukhe_platform::perms::create_dir_all_private(&parent)
      .with_context(|| format!("create the workspaces dir {}", parent.display()))?;
    let root = parent.join(child_id);
    move_legacy_workspace(&legacy.join(child_id), &root).with_context(|| {
      format!(
        "move child {child_id}'s workspace to the work root {}",
        root.display()
      )
    })?;
    Ok(root)
  }
}

const WORKSPACES_DIR: &str = "workspaces";

const EPHEMERAL_PARENT: &str = "ephemeral";

fn move_legacy_workspace(old: &Path, new: &Path) -> std::io::Result<()> {
  let mut link = old.as_os_str().to_os_string();
  link.push(".link");
  let link = PathBuf::from(link);
  let is_link = |path: &Path| match std::fs::symlink_metadata(path) {
    Ok(meta) => Ok(Some(meta.file_type().is_symlink())),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
    Err(error) => Err(error),
  };
  match is_link(old)? {
    None if is_link(&link)? == Some(true) => return std::fs::rename(&link, old),
    Some(true) | None => return Ok(()),
    Some(false) => {}
  }
  let mut staging = old.as_os_str().to_os_string();
  staging.push(".staging");
  match std::fs::remove_dir_all(PathBuf::from(staging)) {
    Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
    Ok(()) | Err(_) => {}
  }
  if is_link(&link)?.is_none() {
    std::os::unix::fs::symlink(new, &link)?;
  }
  eukhe_platform::move_dir(old, new)?;
  std::fs::rename(&link, old)
}

pub(crate) const RLM_CANCEL: &str = "rlmCancel";
pub(crate) const RLM_CONFIRM: &str = "rlmConfirmSession";
pub(crate) const RLM_SUBMISSION: &str = "rlmConfirmedSubmission";

#[derive(serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub(crate) struct ChildReceipt {
  pub(crate) generation: String,
  pub(crate) submission: eukhe_durable::types::SubmissionId,
  pub(crate) answer: eukhe_durable::types::EntryId,
}

mod durable_host;
mod first_prompt;
mod lifecycle;

#[cfg(test)]
mod tests;
