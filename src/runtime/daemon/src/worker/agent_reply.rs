use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::orchestration::agent_messaging::{
  create_agent_reply_prompt, AGENT_REPLY_CUSTOM_TYPE, AGENT_REPLY_OWED_CUSTOM_TYPE,
};
use eukhe_core::storage::{custom_entry_draft, is_input_entry, CUSTOM_ENTRY};
use eukhe_durable::harness::types::{InputSubmissionDraft, WriteSubmissionDraft};
use eukhe_durable::harness::Harness;
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::{
  EntryId, EntryRecord, InputSubmission, SubmissionState, WriteSubmission,
};
use eukhe_types::pi_ai::UserContent;
use serde_json::{json, Value};

use super::durable_host::suspended::resubmit_request;
use super::durable_host::wire_messages::entry_wire_message;
use super::input::PromptError;
use super::{lock_core, CommandResult, SessionCore, Worker};

const DELIVERY_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct OwedReply {
  id: String,
  reply_to: String,
  reply_to_session_id: String,
  reply_to_session_file: Option<String>,
  request_id: String,
}

impl OwedReply {
  fn from_entry(entry: &EntryRecord) -> Option<Self> {
    if entry.kind != CUSTOM_ENTRY.kind() {
      return None;
    }
    let data = entry.data.as_ref()?;
    if data.get("customType")?.as_str()? != AGENT_REPLY_OWED_CUSTOM_TYPE {
      return None;
    }
    eukhe_chord::json::from_json(data.get("details")?).ok()
  }

  async fn answered_turn(
    &self,
    harness: &Harness,
    marker: &EntryRecord,
  ) -> SessionResult<Option<(EntryId, EntryId)>> {
    let storage = Arc::clone(harness.storage());
    let conversation = marker.conversation_id;
    let entry = marker.id;
    let notice = format!("agent-reply-owed:{}", self.id);
    let mut request = self.request_id.clone();
    harness
      .read_on_line(async move {
        let cx = &BACKGROUND_CONTEXT;
        let Some(record) = storage
          .submission_by_request(conversation, &notice, cx)
          .await?
        else {
          return Ok(None);
        };
        if record.state != SubmissionState::Write(WriteSubmission::Done { entry }) {
          return Ok(None);
        }
        let mut previous = record.id;
        while let Some(input) = storage
          .submission_by_request(conversation, &request, cx)
          .await?
        {
          if input.id <= previous {
            break;
          }
          match input.state {
            SubmissionState::Input(InputSubmission::Done { entry, answer }) => {
              return Ok(Some((entry, answer)));
            }
            SubmissionState::Input(InputSubmission::Unanswered {
              entry: None,
              reason,
              ..
            }) if reason == "aborted" => {
              previous = input.id;
              request = resubmit_request(input.id);
            }
            SubmissionState::Input(_) | SubmissionState::Write(_) => break,
          }
        }
        Ok(None)
      })
      .await
  }
}

fn turn_answer(
  core: &Mutex<SessionCore>,
  epoch: u64,
  (input, answer): (EntryId, EntryId),
) -> Option<String> {
  let row = {
    let core = lock_core(core);
    let view = core.view.as_ref().filter(|view| view.epoch == epoch)?;
    let mut entries = view.translator.mirror().entries.iter().rev();
    let row = entries.find(|row| row.id == answer)?;
    if entries.find(|row| is_input_entry(row))?.id != input {
      return None;
    }
    Arc::clone(row)
  };
  let message = entry_wire_message(&row)?;
  if message["role"] != "assistant" || message["stopReason"] != "stop" {
    return None;
  }
  let text = crate::types::message_text(&message);
  (!text.trim().is_empty()).then_some(text)
}

pub(crate) struct AgentReplies {
  supervisor_socket: PathBuf,
  claimed: Mutex<HashSet<String>>,
}

impl AgentReplies {
  pub(crate) fn new(supervisor_socket: PathBuf) -> Self {
    Self {
      supervisor_socket,
      claimed: Mutex::new(HashSet::new()),
    }
  }

  pub(super) fn deliver_latest(self: &Arc<Self>, core: &Arc<Mutex<SessionCore>>) {
    if self.supervisor_socket.as_os_str().is_empty() {
      return;
    }
    let (owed, marker, harness, epoch, from) = {
      let core = lock_core(core);
      let (Some(view), Some(durable)) = (&core.view, &core.durable) else {
        return;
      };
      let entries = &view.translator.mirror().entries;
      let Some((owed, marker)) = entries
        .iter()
        .rev()
        .find_map(|row| OwedReply::from_entry(row).map(|owed| (owed, row)))
      else {
        return;
      };
      if self
        .claimed
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(&owed.id)
      {
        return;
      }
      let from = core
        .session_name
        .clone()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| core.active_session_id.clone());
      (
        owed,
        Arc::clone(marker),
        durable.harness.clone(),
        view.epoch,
        from,
      )
    };
    let replies = Arc::clone(self);
    let core = Arc::clone(core);
    tokio::spawn(async move {
      match owed.answered_turn(&harness, &marker).await {
        Ok(Some(turn)) => {
          if let Some(answer) = turn_answer(&core, epoch, turn) {
            replies.deliver(owed, answer, from).await;
          }
        }
        Ok(None) => {}
        Err(error) => eprintln!("eukhe-daemon worker: reading the owed reply failed: {error:#}"),
      }
    });
  }

  async fn deliver(&self, owed: OwedReply, answer: String, from: String) {
    if !self
      .claimed
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(owed.id.clone())
    {
      return;
    }
    let sent = crate::supervisor_link::SupervisorLink::new(self.supervisor_socket.clone())
      .request_success(
        json!({
            "type": "agent_reply",
            "activeSessionId": owed.reply_to,
            "expectedSessionId": owed.reply_to_session_id,
            "expectedSessionFile": owed.reply_to_session_file,
            "from": from,
            "text": answer,
            "replyId": owed.id,
        }),
        DELIVERY_TIMEOUT,
      )
      .await;
    if let Err(error) = sent {
      self
        .claimed
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&owed.id);
      eprintln!(
        "eukhe-daemon worker: delivering the reply to session {} failed: {error:#}",
        owed.reply_to
      );
    }
  }
}

impl Worker {
  /// # Errors
  pub(super) fn owed_reply(
    payload: &Value,
    input: &mut InputSubmissionDraft,
  ) -> Result<Option<WriteSubmissionDraft>, PromptError> {
    let Some(reply_to) = payload["replyTo"].as_str().filter(|id| !id.is_empty()) else {
      return Ok(None);
    };
    let Some(session_id) = payload["replyToSessionId"]
      .as_str()
      .filter(|id| !id.is_empty())
    else {
      return Err(PromptError::Message(
        "Cannot identify the session awaiting the agent reply".to_owned(),
      ));
    };
    let id = format!("reply_{}", uuid::Uuid::new_v4());
    let request = input.request_id.get_or_insert_with(|| id.clone());
    let entry = custom_entry_draft(
      AGENT_REPLY_OWED_CUSTOM_TYPE,
      UserContent::Text(String::new()),
      false,
      Some(json!({
        "id": id,
        "replyTo": reply_to,
        "replyToSessionId": session_id,
        "replyToSessionFile": payload["replyToSessionFile"],
        "requestId": request,
      })),
      crate::util::now_ms(),
    )
    .map_err(|error| PromptError::Message(error.to_string()))?;
    Ok(Some(WriteSubmissionDraft {
      request_id: Some(format!("agent-reply-owed:{id}")),
      entry,
    }))
  }

  pub(crate) fn deliver_owed_reply(&self) {
    self.agent_replies.deliver_latest(&self.core);
  }

  pub(crate) async fn handle_agent_reply(&self, payload: &Value) -> CommandResult {
    let _gate = self.replacement_gate.lock().await;
    let hosted = self.ready_session()?;
    let field = |key: &str| payload.get(key).and_then(Value::as_str);
    let (Some(from), Some(text), Some(reply_id)) = (field("from"), field("text"), field("replyId"))
    else {
      anyhow::bail!("agent_reply needs from, text, and replyId");
    };
    if !lock_core(&self.core).matches_expected_session(payload) {
      anyhow::bail!("The worker no longer hosts the session awaiting this agent reply");
    }
    let entry = custom_entry_draft(
      AGENT_REPLY_CUSTOM_TYPE,
      UserContent::Text(create_agent_reply_prompt(from, text)),
      true,
      Some(json!({ "id": reply_id, "from": from, "message": text })),
      crate::util::now_ms(),
    )?;
    hosted
      .main()?
      .submit(
        WriteSubmissionDraft {
          request_id: Some(format!("agent-reply:{reply_id}")),
          entry,
        },
        &BACKGROUND_CONTEXT,
      )
      .await?;
    Ok(None)
  }
}

#[cfg(test)]
#[path = "agent_reply_tests.rs"]
mod tests;
