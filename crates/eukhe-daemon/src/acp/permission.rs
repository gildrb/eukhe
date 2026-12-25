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

/// The daemon client capability an ACP attach advertises.
pub(crate) const CAPABILITY: &str = "editor_permission";
/// The outbound daemon frame that asks.
pub(crate) const FRAME: &str = "editor_permission";
/// The ACP client method (a client baseline method in ACP v1).
const METHOD: &str = "session/request_permission";
const ALLOW_OPTION: &str = "allow";

/// The editor's `outcome` in a permission answer.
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

/// One `editor_permission` frame off the daemon link.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PermissionFrame {
  pub(crate) active_session_id: String,
  pub(crate) request: EditorPermissionRequest,
}

/// The editor's answer to one request: its `result`, or its `error`.
type Reply = Result<Value, Value>;

/// The requests this agent sent the editor and has no answer for yet.
/// `None` once the editor left (stdin closed): nothing more is asked, and
/// every pending question ends unanswered.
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
  /// Reserve the id of one request to the editor; `None` once it left.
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

  /// The editor answered request `id`; an id this agent never sent (or
  /// already settled) is dropped.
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

  /// The editor left: every pending question ends unanswered.
  pub(crate) fn close(&self) {
    self.pending.lock().unwrap().take();
  }
}

/// The editor's verdict from its answer. Only the allow option allows:
/// the reject option, a cancelled turn, an unknown outcome, and an error
/// refuse; method-not-found means the editor cannot be asked.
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

/// The ACP tool kind the editor shows for an effect of `classes`.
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

/// The `session/request_permission` params (ACP v1): the tool call the
/// effect belongs to, pending until the editor answers, titled with the
/// command, and the allow / reject options. The tool call is the root
/// session's own (the editor is shown it as a `tool_call`); a subagent's
/// tool call, or an effect of no tool call, gets an id of its own.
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

/// Ask the editor and wait for its verdict; `None` when the editor left
/// before answering (nothing is answered then).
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

/// Who answers one `editor_permission` frame: the editor of the hosted ACP
/// session (its id and the request params), or no one.
pub(crate) struct Asked {
  pub(crate) acp_session_id: String,
  pub(crate) params: Value,
}

/// Answer one `editor_permission` frame on the daemon link. `asked` is
/// `None` when there is no editor to ask (no hosted ACP session, or its
/// editor does not serve the method): the answer is `unsupported` at
/// once and the effect runs. An editor that answers the method as unknown
/// is never asked again in that ACP session. An editor that leaves
/// unanswered gets no answer sent for it.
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
  // A question the daemon already dropped (its step was cancelled)
  // refuses the answer; nothing waits on it any more.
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
