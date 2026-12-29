use crate::types::{message_role, BlockKind, MessageRole};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_core::lifecycle::submission::{HostedPrompt, PromptReply};
use eukhe_core::orchestration::children::Wake;
use eukhe_core::storage::input_entry;
use eukhe_durable::harness::types::{InputEntry, InputSubmissionDraft, WhenBusy};
use eukhe_durable::harness::{Conversation, SubmissionHandle};
use eukhe_durable::session::SessionError;
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::{ImageContent, TextContent, UserContent, UserContentBlock};
use serde_json::{json, Value};

use super::durable_host::suspended::WithdrawnInput;
use super::{lock_core, CommandResult, HostedSession, RunAdmission, Worker};
use crate::agent_message_delivery::{AgentMessageDelivery, Recipient, RecipientRun};
use crate::compaction::durable::ManualCompactionError;
use crate::compaction::{CompactionManager, RunningTurn};
use crate::error_chain::ErrorChain;
use crate::prompt_admission::{AdmissionCancelled, CommittedAdmission, PendingAdmission};
use crate::setting_switches::SwitchError;

#[derive(Debug, thiserror::Error)]
pub(crate) enum InputRowError {
  #[error(transparent)]
  Content(#[from] serde_json::Error),
  #[error(transparent)]
  Details(#[from] eukhe_chord::json::JsonError),
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum AdmitError {
  #[error(transparent)]
  Row(#[from] InputRowError),
  #[error(transparent)]
  Session(#[from] SessionError),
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

  /// # Errors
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

  /// # Errors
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
    .is_some_and(crate::child_status_notices::is_reserved_child_status_custom_type)
  {
    return Err(crate::child_status_notices::reserved_intake_error());
  }
  Ok(row)
}

/// # Errors
pub(crate) async fn submit_input(
  conversation: &Conversation,
  request: &InputRequest,
  _admission: &RunAdmission,
  cx: &Context,
) -> Result<SubmissionHandle, AdmitError> {
  Ok(conversation.submit(request.draft()?, cx).await?)
}

fn prompt_error(error: &SessionError) -> PromptError {
  if let SessionError::Other(source) = error {
    if source.is::<eukhe_core::budget::MessageError>() {
      return PromptError::PrefixRefused(source.to_string());
    }
  }
  PromptError::Message(ErrorChain(error).to_string())
}

async fn compact_session_command(
  compaction: &CompactionManager,
  hosted: &HostedSession,
  main: &Conversation,
  session_command: &eukhe_core::lifecycle::SessionCommand,
  running_turn: RunningTurn,
  core: &Arc<std::sync::Mutex<super::SessionCore>>,
  mut committed: Option<CommittedAdmission>,
) -> Result<(), String> {
  let admission = RunAdmission::enter(core).await;
  start_command(&mut committed).map_err(|error| error.to_string())?;
  let cx = &BACKGROUND_CONTEXT;
  eukhe_core::lifecycle::commit_session_command_echo(main, session_command, cx)
    .await
    .map_err(|error| error.to_string())?;
  let instructions = (!session_command.args.is_empty()).then(|| session_command.args.clone());
  let outcome = match compaction
    .compact(instructions, running_turn, &admission)
    .await
  {
    Ok(_) | Err(ManualCompactionError::Skipped(_) | ManualCompactionError::Aborted) => Ok(()),
    Err(error @ ManualCompactionError::Failed(_)) => {
      let message = error.to_string();
      match eukhe_core::lifecycle::commit_session_command_failure(
        main,
        session_command,
        &message,
        cx,
      )
      .await
      {
        Ok(()) => Err(message),
        Err(commit) => Err(commit.to_string()),
      }
    }
  };
  hosted.events_delivered().await;
  outcome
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

enum InputReply<'a> {
  Queued,
  Agent(&'a AgentMessageDelivery, RecipientRun),
}

impl InputReply<'_> {
  fn acknowledgement(&self) -> Option<Value> {
    matches!(self, Self::Queued).then(|| json!({ "queued": true }))
  }
}

impl Worker {
  async fn hold_input(
    core: &Arc<std::sync::Mutex<super::SessionCore>>,
    events: &Arc<super::EventPump>,
    hosted: &HostedSession,
    input: InputSubmissionDraft,
  ) -> Result<(), SessionError> {
    let held = WithdrawnInput {
      id: None,
      mode: input.when_busy.unwrap_or(WhenBusy::FollowUp).into(),
      content: input.content,
      entry: input.entry,
      origin: input.origin,
      request: Some(
        input
          .request_id
          .unwrap_or_else(|| format!("held:{}", uuid::Uuid::new_v4())),
      ),
    };
    super::mutate_withdrawn(hosted, core, events, move |mut state| {
      state.held.push(held);
      (state, ())
    })
    .await
  }

  pub(super) async fn handle_prompt(
    &self,
    command: &str,
    payload: &Value,
  ) -> Result<Option<Value>, PromptError> {
    let hosted = self
      .ready_session()
      .map_err(|error| PromptError::Message(error.to_string()))?;
    let message = payload
      .get("message")
      .and_then(Value::as_str)
      .unwrap_or_default();
    let images = parse_prompt_images(payload);
    if message.is_empty() && images.is_empty() {
      return Err(PromptError::Empty);
    }
    let custom_row = intake_custom_message(payload).map_err(PromptError::Message)?;
    let admission_id = payload
      .get("admissionId")
      .and_then(Value::as_str)
      .filter(|id| !id.is_empty());
    let pending = admission_id.map(|id| self.prompt_admissions.register(id));
    let cancelled = |error: AdmissionCancelled| PromptError::Message(error.to_string());
    let commit_admission = || {
      pending
        .map(PendingAdmission::commit)
        .transpose()
        .map_err(cancelled)
    };
    if images.is_empty() && custom_row.is_none() {
      if let Some(on) = budget_toggle(message) {
        let mut committed = commit_admission()?;
        start_command(&mut committed).map_err(cancelled)?;
        return self
          .answer_budget_limits(on)
          .await
          .map_err(PromptError::Limits);
      }
      if let Some(prompt_command) = eukhe_core::lifecycle::classify_prompt_command(message) {
        let committed = commit_admission()?;
        let queue_behind_turn =
          payload.get("streamingBehavior").and_then(Value::as_str) == Some("followUp");
        let result = match prompt_command {
          eukhe_core::lifecycle::PromptCommand::Session(session_command) => {
            self
              .run_session_command(
                hosted,
                command,
                session_command,
                queue_behind_turn,
                committed,
              )
              .await
          }
          eukhe_core::lifecycle::PromptCommand::Removed(removed_command) => {
            self
              .run_removed_command(hosted, removed_command, committed)
              .await
          }
        };
        return result.map_err(PromptError::Message);
      }
    }
    let committed = commit_admission()?;
    let when_busy = match payload.get("streamingBehavior").and_then(Value::as_str) {
      Some("steer") => WhenBusy::Steer,
      Some(_) | None => WhenBusy::FollowUp,
    };
    let request = InputRequest {
      text: message.to_owned(),
      images,
      custom_row,
      when_busy,
      request_id: admission_id.map(str::to_owned),
      origin: InputOrigin::User,
    };
    let reply = if command == "prompt_and_wait" {
      PromptReply::Wait
    } else {
      PromptReply::Acknowledge
    };
    let input = request
      .into_draft()
      .map_err(|error| PromptError::Message(ErrorChain(&error).to_string()))?;
    let preceding = payload
      .get("replyTo")
      .and_then(Value::as_str)
      .filter(|id| !id.is_empty())
      .map(Self::owed_reply)
      .transpose()
      .map_err(|error| PromptError::Message(error.to_string()))?;
    let admission = RunAdmission::enter(&self.core).await;
    let starting = committed
      .map(CommittedAdmission::start)
      .transpose()
      .map_err(cancelled)?;
    let session = hosted.session().map_err(|error| prompt_error(&error))?;
    let owner = self.this.get().cloned();
    let target = Arc::clone(&hosted);
    let prompt = HostedPrompt {
      input,
      preceding,
      reply,
      title: Box::new(move |text| {
        if let Some(worker) = owner.and_then(|worker| worker.upgrade()) {
          worker.start_title(&target, text);
        }
      }),
    };
    if self.input_pauses.paused() {
      let core = Arc::clone(&self.core);
      let events = Arc::clone(&self.events);
      session
        .hold_prompt(prompt, move |held| async move {
          Self::hold_input(&core, &events, &hosted, held).await?;
          if let Some(starting) = starting {
            starting.held();
          }
          drop(admission);
          Ok(())
        })
        .await
        .map_err(|error| prompt_error(&error))?;
      return match reply {
        PromptReply::Wait => Err(PromptError::Message("Session input is paused".to_owned())),
        PromptReply::Acknowledge => Ok(None),
      };
    }
    let outcome = session
      .deliver_prompt(
        prompt,
        move |ticket| {
          let placed = starting.map(|starting| starting.admitted(ticket));
          drop(admission);
          placed
        },
        self.heard_waking(&hosted),
      )
      .await
      .map_err(|error| prompt_error(&error))?;
    if reply == PromptReply::Wait {
      hosted.events_delivered().await;
    }
    outcome.map_err(|error| PromptError::Message(error.to_string()))?;
    Ok(None)
  }

  async fn deliver_input(
    &self,
    hosted: &Arc<HostedSession>,
    request: &InputRequest,
    reply: InputReply<'_>,
  ) -> CommandResult {
    if self.input_pauses.paused() {
      Self::hold_input(&self.core, &self.events, hosted, request.draft()?).await?;
      return Ok(reply.acknowledgement());
    }
    let admission = RunAdmission::enter(&self.core).await;
    submit_input(&hosted.main()?, request, &admission, &BACKGROUND_CONTEXT)
      .await
      .map_err(|error| anyhow::anyhow!("{}", ErrorChain(&error)))?;
    drop(admission);
    if let InputReply::Agent(delivery, run) = reply {
      heard(hosted, Wake::Waits).await;
      return Ok(Some(delivery.receipt(run)));
    }
    self.heard_waking(hosted).await;
    Ok(reply.acknowledgement())
  }

  async fn run_session_command(
    &self,
    hosted: Arc<HostedSession>,
    command: &str,
    session_command: eukhe_core::lifecycle::SessionCommand,
    queue_behind_turn: bool,
    mut committed: Option<CommittedAdmission>,
  ) -> Result<Option<Value>, String> {
    let session = hosted.session().map_err(|error| error.to_string())?;
    let main = session.main();
    if session_command.name == eukhe_core::lifecycle::SessionCommandName::Compact {
      return self
        .run_compact_command(
          hosted,
          main,
          command,
          session_command,
          queue_behind_turn,
          committed,
        )
        .await;
    }
    start_command(&mut committed).map_err(|error| error.to_string())?;
    let outcome = eukhe_core::lifecycle::execute_session_command(
      &session,
      &main,
      &session_command,
      &BACKGROUND_CONTEXT,
    )
    .await;
    hosted.events_delivered().await;
    if let Some(error) = outcome.refinement_failed() {
      self.emit_worker_event(eukhe_types::daemon::SessionEvent::RefineFailed {
        error: error.to_string(),
      });
    }
    if let Some(error) = outcome.error {
      Err(error.to_string())
    } else {
      Ok(outcome.rule_result.map(|text| json!({ "text": text })))
    }
  }

  async fn run_removed_command(
    &self,
    hosted: Arc<HostedSession>,
    removed: eukhe_core::lifecycle::RemovedCommand,
    mut committed: Option<CommittedAdmission>,
  ) -> Result<Option<Value>, String> {
    let session = hosted.session().map_err(|error| error.to_string())?;
    let main = session.main();
    start_command(&mut committed).map_err(|error| error.to_string())?;
    eukhe_core::lifecycle::execute_removed_command(&main, &removed, &BACKGROUND_CONTEXT)
      .await
      .map_err(|error| error.to_string())?;
    hosted.events_delivered().await;
    Ok(None)
  }

  async fn run_compact_command(
    &self,
    hosted: Arc<HostedSession>,
    main: Conversation,
    command: &str,
    session_command: eukhe_core::lifecycle::SessionCommand,
    queue_behind_turn: bool,
    committed: Option<CommittedAdmission>,
  ) -> Result<Option<Value>, String> {
    let busy = self.core.lock().unwrap().is_busy();
    if !(busy && queue_behind_turn) {
      return compact_session_command(
        &self.compaction,
        &hosted,
        &main,
        &session_command,
        RunningTurn::Interrupt,
        &self.core,
        committed,
      )
      .await
      .map(|()| None);
    }
    let compaction = self.compaction.clone();
    let core = Arc::clone(&self.core);
    let queued = async move {
      main
        .wait_for_idle(&BACKGROUND_CONTEXT)
        .await
        .map_err(|error| error.to_string())?;
      compact_session_command(
        &compaction,
        &hosted,
        &main,
        &session_command,
        RunningTurn::Keep,
        &core,
        committed,
      )
      .await
    };
    if command == "prompt_and_wait" {
      return queued.await.map(|()| None);
    }
    tokio::spawn(async move {
      if let Err(error) = queued.await {
        eprintln!("eukhe-daemon: the queued /compact failed: {error}");
      }
    });
    Ok(Some(json!({ "compactionQueued": true })))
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
      .deliver_input(&hosted, &request, InputReply::Queued)
      .await
  }

  pub(crate) async fn handle_worker_deliver_message(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let message = AgentMessageDelivery::validated_message(payload)?;
    if self.agent_messages.paused() {
      anyhow::bail!("Agent messaging is paused");
    }
    let (delivery, run) = {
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
      let pending = core.view.as_ref().map_or(0, |view| view.inbox.len());
      let run = if core.is_busy() {
        RecipientRun::Busy
      } else {
        RecipientRun::Idle
      };
      let delivery = AgentMessageDelivery::prepare(payload, message, &recipient, pending, target)?;
      (delivery, run)
    };
    delivery
      .record_child_reply(hosted.harness(), || Ok(hosted.main()?))
      .await;
    self
      .deliver_input(
        &hosted,
        &delivery.request,
        InputReply::Agent(&delivery, run),
      )
      .await
  }
}

async fn heard(hosted: &HostedSession, wake: Wake) {
  if let Err(error) = hosted
    .deps()
    .run_pause
    .message(wake, &BACKGROUND_CONTEXT)
    .await
  {
    eprintln!("eukhe-daemon worker: the run pause missed a message: {error:#}");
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

  fn heard_waking(&self, hosted: &Arc<HostedSession>) -> impl Future<Output = ()> + Send + 'static {
    let parent = self.wake_parent(hosted);
    let hosted = Arc::clone(hosted);
    async move {
      let pause = &hosted.deps().run_pause;
      let was_paused = pause.view().paused;
      heard(&hosted, Wake::Wakes).await;
      if !was_paused || pause.view().paused {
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

pub(crate) fn budget_toggle(message: &str) -> Option<bool> {
  let mut words = message.split_whitespace();
  let toggle = match (words.next(), words.next()) {
    (Some("/budget"), Some("on")) => true,
    (Some("/budget"), Some("off")) => false,
    (_, _) => return None,
  };
  words.next().is_none().then_some(toggle)
}
