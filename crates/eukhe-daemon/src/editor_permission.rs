use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eukhe_types::daemon::DaemonCommand;
use eukhe_types::effects::{EditorPermissionRequest, EditorVerdict};
use futures::future::BoxFuture;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tokio::sync::oneshot;

use crate::protocol::{response_failure, response_success, DaemonOutbound, DaemonResponse};
use crate::worker::{lock_core, EventPump, OutboundFrame, SessionCore};

pub(crate) const EDITOR_PERMISSION_CAPABILITY: &str = "editor_permission";

const ANSWER_COMMAND: &str = "answer_editor_permission";

const RELAY_COMMAND: &str = "relay_editor_permission";

pub(crate) type Relay =
  Arc<dyn Fn(Value) -> BoxFuture<'static, anyhow::Result<DaemonResponse>> + Send + Sync>;

enum Route {
  Parent(String, EditorPermissionRequest),
  Editors(oneshot::Receiver<EditorVerdict>),
  Nobody,
}

#[derive(Clone)]
pub(crate) struct EditorPermissions {
  core: Arc<Mutex<SessionCore>>,
  events: Arc<EventPump>,
  active_session_id: String,
  relay: Relay,
  open: Arc<Mutex<HashMap<String, oneshot::Sender<EditorVerdict>>>>,
  unsupported: Arc<AtomicBool>,
}

impl EditorPermissions {
  pub(crate) fn new(
    core: Arc<Mutex<SessionCore>>,
    events: Arc<EventPump>,
    active_session_id: String,
    relay: Relay,
  ) -> Self {
    Self {
      core,
      events,
      active_session_id,
      relay,
      open: Arc::default(),
      unsupported: Arc::default(),
    }
  }

  fn lock_open(&self) -> MutexGuard<'_, HashMap<String, oneshot::Sender<EditorVerdict>>> {
    self.open.lock().unwrap_or_else(PoisonError::into_inner)
  }

  #[tracing::instrument(skip_all, fields(request_id = %request.request_id))]
  pub(crate) async fn ask(&self, request: EditorPermissionRequest) -> EditorVerdict {
    let route = self.route(request);
    let verdict = match route {
      Route::Parent(parent, request) => return self.relay_up(parent, request).await,
      Route::Nobody => return EditorVerdict::Allow,
      Route::Editors(answer) => answer.await.unwrap_or(EditorVerdict::Allow),
    };
    if verdict == EditorVerdict::Unsupported {
      self.unsupported.store(true, Ordering::SeqCst);
    }
    verdict
  }

  fn route(&self, mut request: EditorPermissionRequest) -> Route {
    let core = lock_core(&self.core);
    if let Some(parent) = core.parent() {
      if request.agent.is_none() {
        request.agent = Some(
          core
            .session_name
            .clone()
            .or_else(|| core.rlm_child_id.clone())
            .unwrap_or_else(|| self.active_session_id.clone()),
        );
      }
      return Route::Parent(parent, request);
    }
    if self.unsupported.load(Ordering::SeqCst) || core.editor_client_ids.is_empty() {
      return Route::Nobody;
    }
    let (answer, receiver) = oneshot::channel();
    self.lock_open().insert(request.request_id.clone(), answer);
    self.send(&request);
    Route::Editors(receiver)
  }

  #[tracing::instrument(skip_all)]
  pub(crate) async fn relay(&self, payload: &Value) -> DaemonResponse {
    let Some(request) = payload
      .get("request")
      .and_then(|request| EditorPermissionRequest::deserialize(request).ok())
    else {
      return response_failure(None, RELAY_COMMAND, "Invalid editor permission relay", None);
    };
    let verdict = self.ask(request).await;
    response_success(None, RELAY_COMMAND, Some(json!({ "verdict": verdict })))
  }

  async fn relay_up(&self, parent: String, request: EditorPermissionRequest) -> EditorVerdict {
    let command = DaemonCommand::RelayEditorPermission {
      id: None,
      active_session_id: parent,
      request,
      rest: Map::default(),
    };
    let command = match serde_json::to_value(&command) {
      Ok(command) => command,
      Err(error) => {
        tracing::error!(%error, "the editor permission relay does not serialize");
        return EditorVerdict::Allow;
      }
    };
    match (self.relay)(command).await {
      Ok(DaemonResponse {
        success: true,
        data,
        ..
      }) => match data
        .as_ref()
        .and_then(|data| data.get("verdict"))
        .map(EditorVerdict::deserialize)
      {
        Some(Ok(verdict)) => verdict,
        Some(Err(error)) => {
          tracing::warn!(%error, "the parent session's editor verdict is invalid");
          EditorVerdict::Allow
        }
        None => {
          tracing::warn!("the parent session's editor permission relay has no verdict");
          EditorVerdict::Allow
        }
      },
      Ok(DaemonResponse { error, .. }) => {
        tracing::warn!(
          ?error,
          "the parent session refused the editor permission relay"
        );
        EditorVerdict::Allow
      }
      Err(error) => {
        tracing::warn!(error = %format!("{error:#}"), "the editor permission relay failed");
        EditorVerdict::Allow
      }
    }
  }

  pub(crate) fn answer(&self, payload: &Value) -> DaemonResponse {
    let request_id = payload
      .get("requestId")
      .and_then(Value::as_str)
      .unwrap_or_default();
    let Some(verdict) = payload
      .get("verdict")
      .and_then(|verdict| EditorVerdict::deserialize(verdict).ok())
    else {
      return response_failure(
        None,
        ANSWER_COMMAND,
        "Invalid editor permission verdict",
        None,
      );
    };
    match self.lock_open().remove(request_id) {
      Some(answer) => {
        let _ = answer.send(verdict);
        response_success(None, ANSWER_COMMAND, None)
      }
      None => response_failure(
        None,
        ANSWER_COMMAND,
        &format!("No open editor permission question: {request_id}"),
        None,
      ),
    }
  }

  pub(crate) fn detached(&self, core: &SessionCore) {
    if core.editor_client_ids.is_empty() {
      self.lock_open().clear();
    }
  }

  fn send(&self, request: &EditorPermissionRequest) {
    let outbound = DaemonOutbound::EditorPermission {
      active_session_id: self.active_session_id.clone(),
      request: request.clone(),
      rest: Map::default(),
    };
    (serde_json::to_vec(&outbound)).map_or_else(
      |error| {
        tracing::error!(%error, "an editor permission frame does not serialize");
      },
      |payload| self.events.send(OutboundFrame::editor_permission(payload)),
    );
  }
}

#[cfg(test)]
#[path = "editor_permission_tests.rs"]
mod tests;
