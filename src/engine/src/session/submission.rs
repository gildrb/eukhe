use std::future::Future;
use std::sync::Arc;

use eukhe_bend::rules::headless::{RunEnd, Unanswered as HeadlessUnanswered};
use eukhe_chord::context::{with_cancel, CancelContext, Context, BACKGROUND_CONTEXT};
use eukhe_chord::json::from_json;
use eukhe_durable::harness::types::{InputSubmissionDraft, WhenBusy, WriteSubmissionDraft};
use eukhe_durable::harness::{
  AbortSubmissionResult, Conversation, Harness, LiveRun, SubmissionHandle, TaskAbortResult,
  LIVE_DOC,
};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::{
  ConversationId, EntryId, SubmissionId, SubmissionState, SubmissionStatus,
};
use eukhe_types::budget::RunKind;
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::{ImageContent, Message, TextContent, UserContent, UserContentBlock};
use futures::future::BoxFuture;
use futures::{FutureExt, TryFutureExt};

use crate::budget::{BudgetGate, MessageError};
use crate::session::{
  classify_prompt_command, execute_removed_command, execute_session_command, EukheSession,
  PromptCommand, SessionCommandError,
};

pub mod configured;
pub mod hosted;
pub mod queue;
pub mod withdrawn;

#[derive(Debug, thiserror::Error)]
#[error("the budget ledger call did not finish: {0}")]
struct LedgerTask(#[source] tokio::task::JoinError);

enum Run {
  Configured,
  Interactive,
  Sdk,
  Scheduled,
}

struct Intake {
  budget: Arc<BudgetGate>,
  run: Run,
  literal: bool,
  title: Option<Title>,
}

type Title = Box<dyn FnOnce(&str) + Send>;

impl Intake {
  async fn prepare(self, busy: bool, content: UserContent) -> SessionResult<UserContent> {
    tokio::task::spawn_blocking(move || {
      let (kind, joins) = match self.run {
        Run::Configured => (self.budget.run_kind().unwrap_or(RunKind::Interactive), busy),
        Run::Interactive => (RunKind::Interactive, busy),
        Run::Sdk => (RunKind::Sdk, false),
        Run::Scheduled => (RunKind::Scheduled, busy),
      };
      let mut content = content;
      let begin = |text: &str| {
        let rest = self.budget.begin_message(kind, joins, text)?;
        if let Some(title) = self.title {
          title(rest.as_deref().unwrap_or(text));
        }
        Ok::<_, MessageError>(rest)
      };
      if self.literal {
        self.budget.begin_message(kind, joins, "")?;
      } else {
        match &mut content {
          UserContent::Text(text) => {
            if let Some(rest) = begin(text)? {
              *text = rest;
            }
          }
          UserContent::Blocks(blocks) => {
            if let Some(UserContentBlock::Text(text)) = blocks.first_mut() {
              if let Some(rest) = begin(&text.text)? {
                text.text = rest.into();
              }
            } else {
              begin("")?;
            }
          }
        }
      }
      Ok::<_, MessageError>(content)
    })
    .await
    .map_err(|error| SessionError::other(LedgerTask(error)))?
    .map_err(SessionError::other)
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PromptReply {
  Acknowledge,
  Wait,
}

pub struct HostedPrompt {
  pub input: InputSubmissionDraft,
  pub preceding: Option<WriteSubmissionDraft>,
  pub reply: PromptReply,
  pub title: Title,
}

#[derive(Clone, Debug)]
pub struct PromptTicket {
  harness: Harness,
  conversation: ConversationId,
  submission: SubmissionId,
}

impl PartialEq for PromptTicket {
  fn eq(&self, other: &Self) -> bool {
    self.submission == other.submission
      && self.conversation == other.conversation
      && Arc::ptr_eq(self.harness.storage(), other.harness.storage())
  }
}

impl Eq for PromptTicket {}

pub enum Withdrawal {
  Aborted,
  Settled,
  NotFound,
}

impl PromptTicket {
  #[must_use]
  pub fn submission(&self) -> SubmissionId {
    self.submission
  }

  /// # Errors
  /// Returns a session error if cancellation or waiting for the active run fails.
  pub fn withdraw(
    self,
    cx: &Context,
  ) -> impl Future<Output = SessionResult<Withdrawal>> + Send + '_ {
    self
      .harness
      .abort_submission(self.submission, Some(self.conversation), cx)
      .and_then(move |result| async move {
        match result {
          AbortSubmissionResult::Aborted => Ok(Withdrawal::Aborted),
          AbortSubmissionResult::Settled => Ok(Withdrawal::Settled),
          AbortSubmissionResult::NotFound => Ok(Withdrawal::NotFound),
          AbortSubmissionResult::AlreadyPlaced => {
            let live = self
              .harness
              .snapshot(&LIVE_DOC, self.conversation, cx)
              .await?;
            let run = live
              .as_ref()
              .and_then(|state| state.get("run"))
              .map(from_json::<LiveRun>)
              .transpose()?;
            let Some(run) = run.filter(|run| run.inputs.contains(&self.submission)) else {
              return Ok(Withdrawal::Settled);
            };
            match self.harness.abort_task(run.task_id, cx).await? {
              TaskAbortResult::Terminal => Ok(Withdrawal::Settled),
              TaskAbortResult::Marked => {
                self.harness.wait_for_task(run.task_id, cx).await?;
                Ok(Withdrawal::Aborted)
              }
            }
          }
        }
      })
  }
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct Unanswered(String);

pub struct PromptReceipt(SubmissionHandle);

struct CancelPrompt(CancelContext);

impl Drop for CancelPrompt {
  fn drop(&mut self) {
    self.0.cancel(None);
  }
}

fn prompt_failure(state: &SubmissionState) -> Option<&str> {
  state
    .detail()
    .and_then(eukhe_chord::json::JsonValue::as_str)
    .filter(|detail| !detail.is_empty())
    .or_else(|| state.reason())
}

impl PromptReceipt {
  /// # Errors
  /// The outer result reports wait failures; the inner result reports an unanswered prompt.
  pub fn completion(
    self,
    cx: &Context,
  ) -> impl Future<Output = SessionResult<Result<(), Unanswered>>> + Send {
    self.0.wait(cx).map_ok(|settled| {
      let state = &settled.record().state;
      if state.status() == SubmissionStatus::Done {
        return Ok(());
      }
      let reason = prompt_failure(state).unwrap_or("Prompt did not complete");
      Err(Unanswered(reason.to_owned()))
    })
  }
}

impl EukheSession {
  /// Read the last input after a run-end event, without waiting past a headless deadline.
  ///
  /// # Errors
  /// Returns an error if the submission or its state cannot be read.
  pub async fn headless_run_end(
    &self,
    last: Option<SubmissionId>,
    cx: &Context,
  ) -> SessionResult<(RunEnd, Option<String>)> {
    let Some(id) = last else {
      return Ok((RunEnd::NoRun, None));
    };
    let Some(handle) = self.harness().submission(id, cx).await? else {
      return Ok((RunEnd::NoRun, None));
    };
    let state = handle.status(cx).await?.state;
    Ok(match state.reason() {
      Some(reason) => (
        RunEnd::Unanswered(HeadlessUnanswered::from_reason(reason)),
        prompt_failure(&state).map(str::to_owned),
      ),
      None if state.is_settled() => (RunEnd::Answered, None),
      None => (
        RunEnd::Unanswered(HeadlessUnanswered::Other),
        Some(format!(
          "the run ended with its input still {:?}",
          state.status()
        )),
      ),
    })
  }

  fn admit_prompt(
    &self,
    conversation: &Conversation,
    input: InputSubmissionDraft,
    run: Run,
    preceding: Option<WriteSubmissionDraft>,
    title: Option<Title>,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<SubmissionHandle>> {
    if let Err(error) = self.conversation_id(conversation) {
      return futures::future::ready(Err(error)).boxed();
    }
    let intake = Intake {
      budget: self.budget(),
      literal: input.entry.is_some() || matches!(run, Run::Scheduled),
      run,
      title,
    };
    conversation.submit_checked(
      input,
      preceding,
      move |busy, content| intake.prepare(busy, content).boxed(),
      cx,
    )
  }

  /// # Errors
  /// Returns an error if budget preparation or prompt admission fails.
  pub fn acknowledge_prompt(
    &self,
    content: UserContent,
    when_busy: WhenBusy,
    cx: &Context,
  ) -> impl Future<Output = SessionResult<()>> + Send {
    let input = InputSubmissionDraft {
      when_busy: Some(when_busy),
      ..InputSubmissionDraft::new(content)
    };
    self
      .admit_prompt(&self.main(), input, Run::Configured, None, None, cx)
      .map_ok(drop)
  }

  async fn sdk_submission(
    &self,
    conversation: &Conversation,
    text: &str,
    cx: &Context,
  ) -> SessionResult<EntryId> {
    let id = self.conversation_id(conversation)?;
    if text.trim().is_empty() {
      return Err(SessionError::type_error("A prompt needs text"));
    }
    let (cx, cancel) = with_cancel(cx);
    let _cancel = CancelPrompt(cancel);
    let submission = self
      .deps()
      .closing
      .admit(|| {
        let input = InputSubmissionDraft {
          when_busy: Some(WhenBusy::Reject),
          ..InputSubmissionDraft::new(text)
        };
        futures::future::ready(self.admit_prompt(conversation, input, Run::Sdk, None, None, &cx))
      })
      .await
      .ok_or_else(|| SessionError::error("Session is closed"))?;
    let harness = self.harness().clone();
    tokio::spawn(async move {
      let handle = submission.await?;
      let settled = match handle.wait(&cx).await {
        Err(error @ SessionError::Aborted(_)) => {
          PromptTicket {
            harness,
            conversation: id,
            submission: handle.id(),
          }
          .withdraw(&BACKGROUND_CONTEXT)
          .await?;
          return Err(error);
        }
        result => result?,
      };
      let state = &settled.record().state;
      state.answer().ok_or_else(|| {
        let reason = prompt_failure(state).unwrap_or("Prompt did not complete");
        SessionError::other(Unanswered(reason.to_owned()))
      })
    })
    .await
    .map_err(SessionError::other)?
  }

  /// # Errors
  /// Returns an error if admission, completion, or waiting for idle fails.
  pub async fn prompt_until_idle(
    &self,
    conversation: &Conversation,
    text: &str,
    cx: &Context,
  ) -> SessionResult<()> {
    self.sdk_submission(conversation, text, cx).await?;
    conversation.wait_for_idle(cx).await
  }

  /// # Errors
  pub async fn prompt_answer(
    &self,
    conversation: &Conversation,
    text: &str,
    cx: &Context,
  ) -> SessionResult<String> {
    let answer = self.sdk_submission(conversation, text, cx).await?;
    let entry = self
      .harness()
      .storage()
      .entry_in(conversation.id(), answer, cx)
      .await?
      .ok_or_else(|| SessionError::error("The prompt's answer is missing"))?;
    let Some([Message::Assistant(message)]) = entry.entry.model.as_deref() else {
      return Err(SessionError::error(
        "The prompt's answer is not an assistant message",
      ));
    };
    let text = eukhe_ai::utils::text::content_text(&message.content, "");
    if text.trim().is_empty() {
      return Err(SessionError::error(
        "The prompt ended without a visible answer",
      ));
    }
    Ok(text.into_owned())
  }

  /// # Errors
  /// Returns an error if the scheduled input cannot be prepared or submitted.
  pub fn submit_scheduled(
    &self,
    input: InputSubmissionDraft,
    cx: &Context,
  ) -> impl Future<Output = SessionResult<PromptReceipt>> + Send {
    let main = self.main();
    let submitted = if input.origin == InputOrigin::QuotaResume {
      main.submit(input, cx)
    } else {
      self.admit_prompt(&main, input, Run::Scheduled, None, None, cx)
    };
    submitted.map_ok(PromptReceipt)
  }

  fn prepare_held(
    &self,
    mut input: InputSubmissionDraft,
    main: &Conversation,
  ) -> impl Future<Output = SessionResult<InputSubmissionDraft>> + Send + 'static {
    let id = main.id();
    let intake = Intake {
      budget: self.budget(),
      run: Run::Interactive,
      literal: input.entry.is_some(),
      title: None,
    };
    main.commit(
      move |tx| async move {
        let busy = tx.doc(&LIVE_DOC, id).await?.get("run")?.is_some();
        input.content = intake.prepare(busy, input.content).await?;
        Ok(input)
      },
      &BACKGROUND_CONTEXT,
    )
  }
}

#[derive(Debug, thiserror::Error)]
pub enum HeadlessError {
  #[error("the session's budget could not be read: {0}")]
  Ledger(#[from] tokio::task::JoinError),
  #[error("the run's budget could not be set: {0}")]
  Budget(#[from] MessageError),
  #[error("{0:#}")]
  Session(#[from] SessionError),
  #[error(transparent)]
  Command(#[from] SessionCommandError),
}

pub struct HeadlessPrompts<'a, I> {
  session: &'a EukheSession,
  conversation: Conversation,
  first: Option<(String, &'a [ImageContent])>,
  remaining: I,
}

async fn headless_message(
  gate: Arc<BudgetGate>,
  joins: bool,
  text: String,
) -> Result<String, HeadlessError> {
  Ok(
    tokio::task::spawn_blocking(move || {
      gate
        .begin_message(RunKind::Headless, joins, &text)
        .map(|rest| rest.unwrap_or(text))
    })
    .await??,
  )
}

impl<'a, I: Iterator<Item = (&'a str, &'a [ImageContent])>> HeadlessPrompts<'a, I> {
  /// # Errors
  /// Returns an error if the headless run's budget cannot be initialized.
  pub fn start(
    session: &'a EukheSession,
    mut prompts: I,
  ) -> impl Future<Output = Result<Self, HeadlessError>> + 'a
  where
    I: 'a,
  {
    let first = prompts.next();
    let text = first.map_or("", |(text, _)| text);
    headless_message(session.budget(), false, text.to_owned()).map_ok(move |text| Self {
      session,
      conversation: session.main(),
      first: first.map(|(_, images)| (text, images)),
      remaining: prompts,
    })
  }

  /// # Errors
  /// Yields an error if budget preparation, command execution, or submission fails.
  pub async fn next(&mut self, cx: &Context) -> Option<Result<(), HeadlessError>> {
    let (text, images) = if let Some(first) = self.first.take() {
      first
    } else {
      let (text, images) = self.remaining.next()?;
      match headless_message(self.session.budget(), true, text.to_owned()).await {
        Ok(text) => (text, images),
        Err(error) => return Some(Err(error)),
      }
    };
    Some(self.run(&text, images, cx).await)
  }

  async fn run(
    &self,
    text: &str,
    images: &[ImageContent],
    cx: &Context,
  ) -> Result<(), HeadlessError> {
    let resources = &self.session.deps().resources;
    let (text, _) = crate::resources::skills::expand_skill_command(text, &resources.skills);
    let text = crate::resources::skills::expand_prompt_template(&text, &resources.prompts);
    match classify_prompt_command(&text) {
      Some(PromptCommand::Session(command)) => {
        let outcome = execute_session_command(self.session, &self.conversation, &command, cx).await;
        if let Some(error) = outcome.error {
          return Err(error.into());
        }
      }
      Some(PromptCommand::Removed(command)) => {
        execute_removed_command(&self.conversation, &command, cx).await?;
      }
      None => {
        let input = InputSubmissionDraft {
          when_busy: Some(WhenBusy::Steer),
          ..InputSubmissionDraft::new(user_content(&text, images.iter().cloned()))
        };
        self.conversation.submit(input, cx).await?.wait(cx).await?;
      }
    }
    Ok(())
  }
}

fn user_content(prompt: &str, images: impl IntoIterator<Item = ImageContent>) -> UserContent {
  let images = images.into_iter();
  let mut blocks = Vec::with_capacity(1 + images.size_hint().0);
  blocks.push(UserContentBlock::Text(TextContent::new(prompt)));
  blocks.extend(images.map(UserContentBlock::Image));
  UserContent::Blocks(blocks)
}

#[cfg(test)]
mod tests;
