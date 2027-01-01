use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;

use anyhow::Context;
use eukhe_types::daemon::{DaemonClientKind, DaemonCommand, DaemonSessionLifecycle};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::daemon_client::DaemonClient;

pub trait DaemonLauncher: Send + Sync + 'static {
  fn ensure(&self) -> impl Future<Output = anyhow::Result<()>> + Send;
}

type EnsureFuture = Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send>>;

#[derive(Clone)]
pub struct SharedDaemonLauncher(Arc<dyn Fn() -> EnsureFuture + Send + Sync>);

impl SharedDaemonLauncher {
  pub fn new(launcher: impl DaemonLauncher) -> Self {
    let launcher = Arc::new(launcher);
    Self(Arc::new(move || -> EnsureFuture {
      let launcher = Arc::clone(&launcher);
      Box::pin(async move { launcher.ensure().await })
    }))
  }

  /// # Errors
  pub async fn ensure(&self) -> anyhow::Result<()> {
    (self.0)().await
  }
}

pub(crate) const ATTACH_CAPABILITIES: [&str; 4] = [
  "attach_snapshot",
  "event_sequence",
  "slim_attach",
  "elide_snapshot_images",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedSession {
  pub id: String,
  pub path: String,
  pub cwd: String,
  pub name: Option<String>,
  pub title: Option<String>,
  pub modified: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedRow {
  path: String,
  id: String,
  cwd: String,
  rlm_depth: u32,
  parent_session_path: Option<String>,
  modified: String,
  name: Option<String>,
  first_message: String,
}

#[derive(Deserialize)]
struct SavedList {
  sessions: Vec<SavedRow>,
}

const LEGACY_SIGNAL_HEADER: &str = "[Signal reply rules: ASD-STE100 Simplified Technical English. Lead with the answer. Max 8 short lines. Max 20 words per sentence. No filler, no prose, no tables. Markdown bold/code only.]";

#[must_use]
pub fn strip_signal_reply_rules(text: &str) -> &str {
  match text.strip_prefix(LEGACY_SIGNAL_HEADER) {
    Some("") => "",
    Some(rest) => rest.strip_prefix("\n\n").unwrap_or(text),
    None => text,
  }
}

/// # Errors
fn root_sessions(data: &Value) -> anyhow::Result<Vec<SavedSession>> {
  let list = SavedList::deserialize(data).context("read the saved-session list")?;
  Ok(
    list
      .sessions
      .into_iter()
      .filter(|row| row.rlm_depth == 0 && row.parent_session_path.is_none())
      .map(|row| {
        let first = strip_signal_reply_rules(&row.first_message);
        let name = row.name.filter(|name| !name.trim().is_empty());
        SavedSession {
          title: name
            .clone()
            .or_else(|| Some(first.to_string()).filter(|first| !first.trim().is_empty())),
          name,
          id: row.id,
          path: row.path,
          cwd: row.cwd,
          modified: row.modified,
        }
      })
      .collect(),
  )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionDir<'a> {
  Configured,
  At(&'a Path),
}

/// # Errors
pub async fn list_root_sessions(
  client: &DaemonClient,
  session_dir: SessionDir<'_>,
  cwd: &Path,
) -> anyhow::Result<Vec<SavedSession>> {
  let session_dir = if let SessionDir::At(dir) = session_dir {
    Some(dir.display().to_string())
  } else {
    None
  };
  let data = client
    .request_ok(DaemonCommand::ListSavedSessions {
      id: None,
      active_session_id: None,
      cwd: Some(cwd.display().to_string()),
      session_dir,
      scope: Value::Null,
      rest: Map::default(),
    })
    .await
    .context("list the saved sessions")?;
  root_sessions(&data)
}

pub struct CreatedSession {
  pub active_session_id: String,
  pub session_id: String,
  pub session_file: String,
}

/// # Errors
pub async fn create_resident(
  client: &DaemonClient,
  session_path: Option<String>,
  config: Value,
) -> anyhow::Result<CreatedSession> {
  let created = client
    .request_ok(DaemonCommand::Create {
      id: None,
      session_path,
      continue_recent: None,
      no_session: None,
      name: None,
      config: Some(config),
      runtime_metadata: None,
      lifecycle: Some(DaemonSessionLifecycle::Resident),
      env: None,
      launch_env: None,
      rest: Map::default(),
    })
    .await
    .context("open the session")?;
  let field = |key: &str| {
    created
      .get(key)
      .and_then(Value::as_str)
      .filter(|value| !value.is_empty())
      .map(str::to_string)
      .with_context(|| format!("the daemon opened a session without {key}"))
  };
  Ok(CreatedSession {
    active_session_id: field("activeSessionId")?,
    session_id: field("sessionId")?,
    session_file: field("sessionFile")?,
  })
}

/// # Errors
pub async fn attach(
  client: &DaemonClient,
  active_session_id: &str,
  kind: DaemonClientKind,
) -> anyhow::Result<Value> {
  request_attach(client, active_session_id, kind, Map::default()).await
}

/// # Errors
/// Refuses a worker that no longer hosts the selected saved session.
pub async fn attach_pinned(
  client: &DaemonClient,
  active_session_id: &str,
  kind: DaemonClientKind,
  session_id: &str,
  session_file: &str,
) -> anyhow::Result<Value> {
  let identity = Map::from_iter([
    ("expectedSessionId".to_owned(), Value::from(session_id)),
    ("expectedSessionFile".to_owned(), Value::from(session_file)),
  ]);
  request_attach(client, active_session_id, kind, identity).await
}

async fn request_attach(
  client: &DaemonClient,
  active_session_id: &str,
  kind: DaemonClientKind,
  rest: Map<String, Value>,
) -> anyhow::Result<Value> {
  client
    .request_ok(DaemonCommand::Attach {
      id: None,
      active_session_id: active_session_id.to_string(),
      client_id: None,
      client_kind: Some(kind),
      capabilities: Some(
        ATTACH_CAPABILITIES
          .into_iter()
          .map(str::to_string)
          .collect(),
      ),
      resume_cursor: None,
      recovery_config: None,
      env: None,
      launch_env: None,
      rest,
    })
    .await
    .context("attach to the session")
}

#[cfg(test)]
#[path = "saved_sessions_tests.rs"]
mod tests;
