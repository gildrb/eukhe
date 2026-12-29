use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use eukhe_types::daemon::DaemonCommand;
use eukhe_types::effects::{EditorPermissionRequest, EditorVerdict, EffectClass};
use serde::Deserialize as _;
use serde_json::{json, Map, Value};
use tokio::sync::{oneshot, Mutex};

use super::daemon::{DaemonAcpState, DaemonLink};
use super::jsonrpc;
use super::types::{AcpToolKind, AcpToolStatus};

pub(crate) const CAPABILITY: &str = "editor_permission";
pub(crate) const FRAME: &str = "editor_permission";
const METHOD: &str = "session/request_permission";
const ALLOW_OPTION: &str = "allow";

#[derive(serde::Deserialize)]
#[serde(tag = "outcome", rename_all = "lowercase")]
enum PermissionOutcome<'a> {
  Selected {
    #[serde(rename = "optionId", borrow)]
    option_id: &'a str,
  },
  #[serde(other)]
  Other,
}
const REJECT_OPTION: &str = "reject";

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PermissionFrame {
  pub(crate) active_session_id: String,
  pub(crate) request: EditorPermissionRequest,
}

type Reply = Result<Value, Value>;

pub(crate) struct EditorRequests {
  next_id: AtomicU64,
  pending: std::sync::Mutex<Option<HashMap<String, oneshot::Sender<Reply>>>>,
}

impl Default for EditorRequests {
  fn default() -> Self {
    EditorRequests {
      next_id: AtomicU64::new(0),
      pending: std::sync::Mutex::new(Some(HashMap::new())),
    }
  }
}

impl EditorRequests {
  fn open(&self) -> Option<(String, oneshot::Receiver<Reply>)> {
    let id = format!(
      "eukhe-permission-{}",
      self.next_id.fetch_add(1, Ordering::SeqCst) + 1
    );
    let (tx, rx) = oneshot::channel();
    self
      .pending
      .lock()
      .unwrap()
      .as_mut()?
      .insert(id.clone(), tx);
    Some((id, rx))
  }

  fn forget(&self, id: &str) {
    if let Some(pending) = self.pending.lock().unwrap().as_mut() {
      pending.remove(id);
    }
  }

  pub(crate) fn settle(&self, id: &Value, reply: Reply) {
    let Some(id) = id.as_str() else {
      return;
    };
    let sender = self
      .pending
      .lock()
      .unwrap()
      .as_mut()
      .and_then(|pending| pending.remove(id));
    if let Some(sender) = sender {
      let _ = sender.send(reply);
    }
  }

  pub(crate) fn close(&self) {
    self.pending.lock().unwrap().take();
  }
}

fn verdict(reply: &Reply) -> EditorVerdict {
  match reply {
    Ok(result) => match PermissionOutcome::deserialize(&result["outcome"]) {
      Ok(PermissionOutcome::Selected { option_id }) if option_id == ALLOW_OPTION => {
        EditorVerdict::Allow
      }
      Ok(PermissionOutcome::Selected { .. } | PermissionOutcome::Other) | Err(_) => {
        EditorVerdict::Reject
      }
    },
    Err(error) if error["code"].as_i64() == Some(jsonrpc::METHOD_NOT_FOUND) => {
      EditorVerdict::Unsupported
    }
    Err(_) => EditorVerdict::Reject,
  }
}

fn kind(classes: &[EffectClass]) -> AcpToolKind {
  let has = |class: EffectClass| classes.contains(&class);
  if has(EffectClass::Exec) {
    AcpToolKind::Execute
  } else if has(EffectClass::Net) {
    AcpToolKind::Fetch
  } else if has(EffectClass::Write) || has(EffectClass::Outside) || has(EffectClass::Protected) {
    AcpToolKind::Edit
  } else {
    AcpToolKind::Other
  }
}

pub(crate) fn request_params(acp_session_id: &str, request: &EditorPermissionRequest) -> Value {
  let tool_call_id = match request.tool_call_id.as_deref() {
    Some(id) if request.agent.is_none() => id.to_string(),
    _ => format!("eukhe-effect-{}", request.request_id),
  };
  let title = if let Some(agent) = request.agent.as_deref() {
    format!("{} (subagent {agent})", request.command)
  } else {
    request.command.clone()
  };
  json!({
      "sessionId": acp_session_id,
      "toolCall": {
          "toolCallId": tool_call_id,
          "title": title,
          "kind": kind(&request.classes),
          "status": AcpToolStatus::Pending,
      },
      "options": [
          { "optionId": ALLOW_OPTION, "name": "Allow", "kind": "allow_once" },
          { "optionId": REJECT_OPTION, "name": "Reject", "kind": "reject_once" },
      ],
  })
}

async fn ask_editor(
  requests: &EditorRequests,
  sink: &tokio::sync::mpsc::WeakUnboundedSender<Value>,
  params: &Value,
) -> Option<EditorVerdict> {
  let (id, answer) = requests.open()?;
  let sent = sink.upgrade().is_some_and(|sink| {
    sink
      .send(jsonrpc::request(&json!(id), METHOD, params))
      .is_ok()
  });
  if !sent {
    requests.forget(&id);
    return None;
  }
  answer.await.ok().map(|reply| verdict(&reply))
}

pub(crate) struct Asked {
  pub(crate) acp_session_id: String,
  pub(crate) params: Value,
}

pub(crate) async fn answer(
  link: Arc<DaemonLink>,
  state: Arc<Mutex<DaemonAcpState>>,
  requests: Arc<EditorRequests>,
  sink: tokio::sync::mpsc::WeakUnboundedSender<Value>,
  frame: PermissionFrame,
  asked: Option<Asked>,
) {
  let verdict = if let Some(asked) = asked {
    {
      let Some(verdict) = ask_editor(&requests, &sink, &asked.params).await else {
        return;
      };
      if verdict == EditorVerdict::Unsupported {
        if let Some(hosted) = state.lock().await.hosted_mut(&asked.acp_session_id) {
          hosted.editor_unsupported = true;
        }
      }
      verdict
    }
  } else {
    EditorVerdict::Unsupported
  };
  let _ = link
    .request(DaemonCommand::AnswerEditorPermission {
      id: None,
      active_session_id: frame.active_session_id,
      request_id: frame.request.request_id,
      verdict,
      rest: Map::default(),
    })
    .await;
}

#[cfg(test)]
#[path = "permission_tests.rs"]
mod tests;
