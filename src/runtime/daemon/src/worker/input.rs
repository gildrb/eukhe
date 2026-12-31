use crate::types::{message_role, BlockKind, MessageRole};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use eukhe_core::orchestration::children::Wake;
use eukhe_core::session::submission::hosted::{
  CompactOutcome, CompactSchedule, CompactTurn, CompactionHost, HostedMessage, Placement,
  PromptDisposition,
};
use eukhe_core::session::submission::queue::{self, QueueReply, QueueSource};
use eukhe_core::session::submission::{HostedPrompt, PromptReply};
use eukhe_core::storage::input_entry;
use eukhe_durable::harness::types::{InputEntry, InputSubmissionDraft, WhenBusy};
use eukhe_durable::session::SessionError;
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::{ImageContent, TextContent, UserContent, UserContentBlock};
use serde_json::{json, Value};

use super::{lock_core, CommandResult, HostedSession, RunAdmission, Worker, WorkerInputs};
use crate::commands::setting_switches::SwitchError;
use crate::compaction::durable::ManualCompactionError;
use crate::compaction::{CompactionManager, RunningTurn};
use crate::hosting::error_chain::ErrorChain;
use crate::observation::child_status_notices;
use crate::prompt_admission::{AdmissionCancelled, CommittedAdmission, PendingAdmission};
use crate::transport::agent_message_delivery::{AgentMessageDelivery, Recipient, RecipientRun};

#[derive(Debug, thiserror::Error)]
pub(crate) enum InputRowError {
  #[error(transparent)]
  Content(#[from] serde_json::Error),
  #[error(transparent)]
  Details(#[from] eukhe_chord::json::JsonError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("Invalid customMessage: expected a custom message object with a customType")]
pub(crate) struct InvalidCustomMessage;

pub(crate) struct InputRequest {
  pub(crate) text: String,
  pub(crate) images: Vec<ImageContent>,
  pub(crate) custom_row: Option<Value>,
  pub(crate) when_busy: WhenBusy,
  pub(crate) request_id: Option<String>,
  pub(crate) origin: InputOrigin,
}

impl InputRequest {
  fn content(&self) -> UserContent {
    let mut blocks = Vec::with_capacity(self.images.len() + 1);
    blocks.push(UserContentBlock::Text(TextContent::new(self.text.clone())));
    blocks.extend(self.images.iter().cloned().map(UserContentBlock::Image));
    UserContent::Blocks(blocks)
  }

  fn entry(&self) -> Result<Option<InputEntry>, InputRowError> {
    let Some(row) = &self.custom_row else {
      return Ok(None);
    };
    let custom_type = row
      .get("customType")
      .and_then(Value::as_str)
      .unwrap_or_default()
      .to_string();
    let content: UserContent = row
      .get("content")
      .cloned()
      .map(serde_json::from_value)
      .transpose()?
      .unwrap_or_else(|| UserContent::Text(self.text.clone()));
    let display = row.get("display").and_then(Value::as_bool).unwrap_or(true);
    let details = row.get("details").cloned().filter(|value| !value.is_null());
    Ok(Some(input_entry(
      custom_type,
      content,
      display,
      details,
      self.origin.clone(),
    )?))
  }

  pub(crate) fn draft(&self) -> Result<InputSubmissionDraft, InputRowError> {
    Ok(InputSubmissionDraft {
      request_id: self.request_id.clone(),
      content: self.content(),
      when_busy: Some(self.when_busy),
      origin: self.origin.clone(),
      entry: self.entry()?,
    })
  }

  pub(crate) fn into_draft(self) -> Result<InputSubmissionDraft, InputRowError> {
    let entry = self.entry()?;
    let mut blocks = Vec::with_capacity(self.images.len() + 1);
    blocks.push(UserContentBlock::Text(TextContent::new(self.text)));
    blocks.extend(self.images.into_iter().map(UserContentBlock::Image));
    Ok(InputSubmissionDraft {
      request_id: self.request_id,
      content: UserContent::Blocks(blocks),
      when_busy: Some(self.when_busy),
      origin: self.origin,
      entry,
    })
  }
}

pub(crate) fn parse_prompt_images(payload: &Value) -> Vec<ImageContent> {
  let Some(images) = payload.get("images").and_then(Value::as_array) else {
    return Vec::new();
  };
  images
    .iter()
    .filter_map(|image| {
      if BlockKind::of(image) != BlockKind::Image {
        return None;
      }
      Some(ImageContent {
        data: image.get("data").and_then(Value::as_str)?.to_string(),
        mime_type: image.get("mimeType").and_then(Value::as_str)?.to_string(),
      })
    })
    .collect()
}

/// # Errors
pub(crate) fn parse_custom_message(
  value: Option<&Value>,
) -> Result<Option<Value>, InvalidCustomMessage> {
  let Some(value) = value.filter(|value| !value.is_null()) else {
    return Ok(None);
  };
  let Some(object) = value.as_object() else {
    return Err(::core::convert::Into::into(InvalidCustomMessage));
  };
  if message_role(value) != Some(MessageRole::Custom) {
    return Err(InvalidCustomMessage);
  }
  if object
    .get("customType")
    .and_then(Value::as_str)
    .is_none_or(str::is_empty)
  {
    return Err(InvalidCustomMessage);
  }
  Ok(Some(value.clone()))
}

fn intake_custom_message(payload: &Value) -> Result<Option<Value>, String> {
  let row =
    parse_custom_message(payload.get("customMessage")).map_err(|error| error.to_string())?;
  if row
    .as_ref()
    .is_some_and(child_status_notices::is_reserved_child_status_custom_type)
  {
    return Err(child_status_notices::reserved_intake_error());
  }
  Ok(row)
}

fn prompt_error(error: &SessionError) -> PromptError {
  if let SessionError::Other(source) = error {
    if source.is::<eukhe_core::budget::MessageError>() {
      return PromptError::PrefixRefused(source.to_string());
    }
  }
  PromptError::Message(ErrorChain(error).to_string())
}

struct WorkerCompaction {
  compaction: CompactionManager,
  hosted: Arc<HostedSession>,
  core: Arc<std::sync::Mutex<super::SessionCore>>,
  committed: Option<CommittedAdmission>,
}

impl CompactionHost for WorkerCompaction {
  type Admission = RunAdmission;

  async fn enter(&mut self) -> Result<Self::Admission, String> {
    let admission = RunAdmission::enter(&self.core).await;
    start_command(&mut self.committed).map_err(|error| error.to_string())?;
    Ok(admission)
  }

  async fn compact(
    &self,
    instructions: Option<String>,
    turn: CompactTurn,
    admission: &Self::Admission,
  ) -> CompactOutcome {
    let turn = match turn {
      CompactTurn::Interrupt => RunningTurn::Interrupt,
      CompactTurn::Keep => RunningTurn::Keep,
    };
    match self.compaction.compact(instructions, turn, admission).await {
      Ok(_) => CompactOutcome::Completed,
      Err(ManualCompactionError::Skipped(_)) => CompactOutcome::Skipped,
      Err(ManualCompactionError::Aborted) => CompactOutcome::Aborted,
      Err(error @ ManualCompactionError::Failed(_)) => CompactOutcome::Failed(error.to_string()),
    }
  }

  async fn events_delivered(&self) {
    self.hosted.events_delivered().await;
  }
}

fn start_command(committed: &mut Option<CommittedAdmission>) -> Result<(), AdmissionCancelled> {
  committed
    .as_mut()
    .map_or(Ok(()), CommittedAdmission::command)
}

pub(super) enum PromptError {
  Empty,
  Message(String),
  PrefixRefused(String),
  Limits(SwitchError),
}

impl Worker {
  pub(super) async fn handle_prompt(
    &self,
    command: &str,
    payload: &Value,
  ) -> Result<Option<Value>, PromptError> {
    let expected =
      payload.get("expectedSessionId").is_some() || payload.get("expectedSessionFile").is_some();
    let pinned = payload["requirePinnedSession"] == true;
    let gate = if expected || pinned {
      let gate = self.replacement_gate.lock().await;
      let core = lock_core(&self.core);
      if expected && !core.matches_expected_session(payload) {
        return Err(PromptError::Message(
          "The worker no longer hosts the requested session".to_owned(),
        ));
      }
      if pinned
        && !core
          .pinned_client_ids
          .iter()
          .any(|id| Some(id.as_str()) == payload["clientId"].as_str())
      {
        return Err(PromptError::Message(
          crate::prompt_admission::ATTACHMENT_CHANGED.to_owned(),
        ));
      }
      Some(gate)
    } else {
      None
    };
    let hosted = self
      .ready_session()
      .map_err(|error| PromptError::Message(error.to_string()))?;
    drop(gate);
    let message = payload
      .get("message")
      .and_then(Value::as_str)
      .unwrap_or_default();
    let images = parse_prompt_images(payload);
    let prompt = HostedMessage::new(message, &images).ok_or(PromptError::Empty)?;
    let custom_row = intake_custom_message(payload).map_err(PromptError::Message)?;
    let admission_id = payload
      .get("admissionId")
      .and_then(Value::as_str)
      .filter(|id| !id.is_empty());
    let pending = admission_id.map(|id| self.prompt_admissions.register(id));
    let cancelled = |error: AdmissionCancelled| PromptError::Message(error.to_string());
    let behavior = match payload.get("streamingBehavior").and_then(Value::as_str) {
      Some("steer") => Some(WhenBusy::Steer),
      Some("followUp") => Some(WhenBusy::FollowUp),
      Some(_) | None => None,
    };
    let reply = if command == "prompt_and_wait" {
      PromptReply::Wait
    } else {
      PromptReply::Acknowledge
    };
    let custom = custom_row.is_some();
    let disposition = PromptDisposition::classify(&prompt, custom, behavior);
    let mut committed = pending
      .map(PendingAdmission::commit)
      .transpose()
      .map_err(cancelled)?;
    if !matches!(disposition, PromptDisposition::Input(_)) {
      lock_core(&self.core).run_gate.clear_child_submission();
    }
    let when_busy = match disposition {
      PromptDisposition::BudgetLimits(on) => {
        start_command(&mut committed).map_err(cancelled)?;
        return self
          .answer_budget_limits(on)
          .await
          .map_err(PromptError::Limits);
      }
      PromptDisposition::Compact(compact) => {
        let session = hosted
          .session()
          .map_err(|error| PromptError::Message(error.to_string()))?;
        let main = session.main();
        let busy = lock_core(&self.core).is_busy();
        let host = WorkerCompaction {
          compaction: self.compaction.clone(),
          hosted,
          core: Arc::clone(&self.core),
          committed,
        };
        return match compact.schedule(main, busy, reply, host) {
          CompactSchedule::Foreground(run) => {
            run.await.map(|()| None).map_err(PromptError::Message)
          }
          CompactSchedule::Background(run) => {
            tokio::spawn(async move {
              if let Err(error) = run.await {
                eprintln!("eukhe-daemon: the queued /compact failed: {error}");
              }
            });
            Ok(Some(json!({ "compactionQueued": true })))
          }
        };
      }
      PromptDisposition::Command(command) => {
        let session = hosted
          .session()
          .map_err(|error| PromptError::Message(error.to_string()))?;
        let main = session.main();
        start_command(&mut committed).map_err(cancelled)?;
        let result = session
          .run_hosted_command(main, command, hosted.events_delivered(), |error| {
            self.emit_worker_event(eukhe_types::daemon::SessionEvent::RefineFailed {
              error: error.to_string(),
            });
          })
          .await
          .map_err(|error| PromptError::Message(error.to_string()))?;
        return Ok(result.map(|text| json!({ "text": text })));
      }
      PromptDisposition::Input(mode) => mode,
    };
    let request = InputRequest {
      text: message.to_owned(),
      images,
      custom_row,
      when_busy,
      request_id: admission_id.map(str::to_owned),
      origin: InputOrigin::User,
    };
    let mut input = request
      .into_draft()
      .map_err(|error| PromptError::Message(ErrorChain(&error).to_string()))?;
    let preceding = Self::owed_reply(payload, &mut input)?;
    let admission = RunAdmission::enter(&self.core).await;
    let starting = committed
      .map(CommittedAdmission::start)
      .transpose()
      .map_err(cancelled)?;
    let session = hosted.session().map_err(|error| prompt_error(&error))?;
    let owner = self.first_prompt_owner();
    let target = Arc::clone(&hosted);
    let prompt = HostedPrompt {
      input,
      preceding,
      reply,
      title: Box::new(move |text| {
        if let Some(worker) = owner.and_then(|worker| worker.upgrade()) {
          worker.start_title(target, text);
        }
      }),
    };
    session
      .submit_hosted(
        prompt,
        WorkerInputs::new(&hosted, &self.core, &self.events)
          .map_err(|error| prompt_error(&error))?,
        move |placement| {
          let placed = starting.and_then(|starting| match placement {
            Placement::Held => {
              starting.held();
              None
            }
            Placement::Admitted(ticket) => {
              if custom {
                admission.record_child_submission(ticket.submission());
              }
              Some(starting.admitted(ticket))
            }
          });
          drop(admission);
          placed
        },
        self.hear(&hosted, Wake::Wakes),
        hosted.events_delivered(),
      )
      .await
      .map_err(|error| prompt_error(&error))?
      .map_err(|error| PromptError::Message(error.to_string()))?;
    Ok(None)
  }

  async fn deliver_input(
    &self,
    hosted: &Arc<HostedSession>,
    request: &InputRequest,
    source: QueueSource<(&AgentMessageDelivery, RecipientRun)>,
  ) -> CommandResult {
    let receipt = source
      .deliver(
        &WorkerInputs::new(hosted, &self.core, &self.events)?,
        request
          .draft()
          .map_err(|error| anyhow::anyhow!("{}", ErrorChain(&error)))?,
        RunAdmission::enter(&self.core).await,
        || self.agent_messages.paused(),
        |error| anyhow::anyhow!("{}", ErrorChain(&error)),
        |wake| self.hear(hosted, wake),
      )
      .await?;
    Ok(match receipt {
      QueueReply::Queued => Some(json!({ "queued": true })),
      QueueReply::Agent((delivery, run)) => Some(delivery.receipt(run)),
      QueueReply::Held => None,
    })
  }

  pub(crate) async fn handle_queue(&self, payload: &Value, when_busy: WhenBusy) -> CommandResult {
    let hosted = self.ready_session()?;
    let message = payload
      .get("message")
      .and_then(Value::as_str)
      .unwrap_or_default();
    let custom_row = intake_custom_message(payload).map_err(anyhow::Error::msg)?;
    let request = InputRequest {
      text: message.to_string(),
      images: parse_prompt_images(payload),
      custom_row,
      when_busy,
      request_id: payload
        .get("requestId")
        .and_then(Value::as_str)
        .map(str::to_string),
      origin: InputOrigin::User,
    };
    self
      .deliver_input(&hosted, &request, QueueSource::User)
      .await
  }

  pub(crate) async fn handle_worker_deliver_message(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let message = AgentMessageDelivery::validated_message(payload)?;
    let _delivery = crate::job_notices::Admitting::start(&self.agent_messages.deliveries);
    let prepare = || {
      let core = lock_core(&self.core);
      let mut target = json!({
          "activeSessionId": core.active_session_id,
          "sessionId": core.session_id,
          "runtimeKind": core.runtime_kind.as_str(),
      });
      if let Some(name) = core.session_name.as_deref().filter(|name| !name.is_empty()) {
        target["sessionName"] = json!(name);
      }
      let recipient = Recipient {
        session_id: (!core.session_id.is_empty()).then_some(core.session_id.as_str()),
        active_session_id: &core.active_session_id,
        session_file: core.session_dir.as_deref(),
      };
      let pending = super::summary::queued_inputs(&core);
      let run = if core.is_busy() {
        RecipientRun::Busy
      } else {
        RecipientRun::Idle
      };
      let delivery = AgentMessageDelivery::prepare(payload, message, &recipient, pending, target)?;
      Ok::<_, anyhow::Error>((delivery, run))
    };
    let (delivery, run) = queue::prepare_agent(
      self.agent_messages.paused(),
      prepare,
      async |(delivery, _)| {
        delivery
          .record_child_reply(hosted.harness(), || Ok(hosted.main()?))
          .await;
      },
    )
    .await?;
    self
      .deliver_input(
        &hosted,
        &delivery.request,
        QueueSource::Agent((&delivery, run)),
      )
      .await
  }
}

const RESUME_MAIN_TIMEOUT: Duration = Duration::from_secs(30);

impl Worker {
  fn wake_parent(&self, hosted: &HostedSession) -> Option<(std::path::PathBuf, String)> {
    let socket = &self.config.supervisor_socket_path;
    if !hosted.deps().role.worker || socket.as_os_str().is_empty() {
      return None;
    }
    let main = {
      let core = lock_core(&self.core);
      core
        .parent_active_session_id
        .clone()
        .or_else(|| core.parent_session_id.clone())
        .or_else(|| {
          core
            .parent_session_path
            .as_deref()
            .map(|path| super::durable_host::storage_for_path(std::path::Path::new(path)).0)
        })
    }?;
    Some((socket.clone(), main))
  }

  fn hear(
    &self,
    hosted: &Arc<HostedSession>,
    wake: Wake,
  ) -> impl Future<Output = ()> + Send + 'static {
    let parent = match wake {
      Wake::Wakes => self.wake_parent(hosted),
      Wake::Waits => None,
    };
    let hosted = Arc::clone(hosted);
    async move {
      let resume = queue::heard(&hosted.deps().run_pause, wake, |error| {
        eprintln!("eukhe-daemon worker: the run pause missed a message: {error:#}");
      })
      .await;
      if !resume {
        return;
      }
      let Some((socket, main)) = parent else {
        return;
      };
      tokio::spawn(async move {
        let resumed = crate::supervisor_link::SupervisorLink::new(socket)
          .request_success(
            json!({ "type": "resume_workers", "activeSessionId": main }),
            RESUME_MAIN_TIMEOUT,
          )
          .await;
        if let Err(error) = resumed {
          eprintln!("eukhe-daemon worker: ending main {main}'s worker pause failed: {error:#}");
        }
      });
    }
  }
}
