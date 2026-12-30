use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_durable::harness::types::{InputEntry, InputSubmissionDraft, WhenBusy};
use eukhe_durable::harness::Conversation;
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::{ImageContent, UserContent, UserContentBlock};

use super::withdrawn::{InputStore, InputTurn};
use super::{Arc, Future, HostedPrompt, PromptReceipt, PromptReply, PromptTicket, Run, Unanswered};
use crate::session::{
  classify_prompt_command, commit_session_command_echo, commit_session_command_failure,
  execute_removed_command, execute_session_command, EukheSession, PromptCommand, SessionCommand,
  SessionCommandError, SessionCommandName, SessionCommandOutcome,
};

pub enum PromptDisposition {
  BudgetLimits(bool),
  Compact(HostedCompaction),
  Command(PromptCommand),
  Input(WhenBusy),
}

pub struct HostedMessage<'a> {
  text: &'a str,
  images: &'a [ImageContent],
}

impl<'a> HostedMessage<'a> {
  #[must_use]
  pub fn new(text: &'a str, images: &'a [ImageContent]) -> Option<Self> {
    (!text.is_empty() || !images.is_empty()).then_some(Self { text, images })
  }
}

impl PromptDisposition {
  #[must_use]
  pub fn classify(message: &HostedMessage<'_>, custom: bool, behavior: Option<WhenBusy>) -> Self {
    if message.images.is_empty() && !custom {
      if let Some(on) = budget_toggle(message.text) {
        return Self::BudgetLimits(on);
      }
      if let Some(command) = classify_prompt_command(message.text) {
        return match command {
          PromptCommand::Session(command) if command.name == SessionCommandName::Compact => {
            Self::Compact(HostedCompaction {
              command,
              follow_up: matches!(behavior, Some(WhenBusy::FollowUp)),
            })
          }
          command => Self::Command(command),
        };
      }
    }
    Self::Input(match behavior {
      Some(WhenBusy::Steer) => WhenBusy::Steer,
      Some(WhenBusy::FollowUp | WhenBusy::Reject) | None => WhenBusy::FollowUp,
    })
  }
}

fn budget_toggle(message: &str) -> Option<bool> {
  let mut words = message.split_whitespace();
  let toggle = match (words.next(), words.next()) {
    (Some("/budget"), Some("on")) => true,
    (Some("/budget"), Some("off")) => false,
    (_, _) => return None,
  };
  words.next().is_none().then_some(toggle)
}

pub struct HeldInput {
  pub mode: WhenBusy,
  pub content: UserContent,
  pub entry: Option<InputEntry>,
  pub origin: InputOrigin,
  pub request: String,
}

impl From<InputSubmissionDraft> for HeldInput {
  fn from(input: InputSubmissionDraft) -> Self {
    Self {
      mode: input.when_busy.unwrap_or(WhenBusy::FollowUp),
      content: input.content,
      entry: input.entry,
      origin: input.origin,
      request: input
        .request_id
        .unwrap_or_else(|| format!("held:{}", uuid::Uuid::new_v4())),
    }
  }
}

pub enum Placement {
  Held,
  Admitted(PromptTicket),
}

impl EukheSession {
  /// # Errors
  pub fn submit_hosted<'a, G, S, W>(
    self: &Arc<Self>,
    prompt: HostedPrompt,
    store: S,
    placed: impl FnOnce(Placement) -> Option<G> + Send + 'static,
    wake: W,
    events_delivered: impl Future<Output = ()> + Send + 'a,
  ) -> impl Future<Output = SessionResult<Result<(), Unanswered>>> + Send + 'a
  where
    G: Send + 'static,
    S: InputStore,
    W: Future<Output = ()> + Send + 'static,
  {
    let reply = prompt.reply;
    let session = Arc::clone(self);
    let run = tokio::spawn(async move {
      let main = store.main();
      let conversation = session.conversation_id(main)?;
      let cx = &BACKGROUND_CONTEXT;
      let mut turn = InputTurn::enter(&store).await;
      let (handle, title) = if turn.paused() {
        drop(turn);
        let input = session.prepare_held(prompt.input, main).await?;
        if input.entry.is_none() {
          let text = match &input.content {
            UserContent::Text(text) => text.as_str(),
            UserContent::Blocks(blocks) => match blocks.first() {
              Some(UserContentBlock::Text(text)) => text.text.as_ref(),
              Some(UserContentBlock::Image(_)) | None => "",
            },
          };
          (prompt.title)(text);
        }
        turn = InputTurn::enter(&store).await;
        if let Some(write) = prompt.preceding {
          main.submit(write, cx).await?;
        }
        let Some(handle) = turn.submit(input).await? else {
          drop(placed(Placement::Held));
          return Ok::<_, SessionError>((
            false,
            match reply {
              PromptReply::Wait => Err(Unanswered("Session input is paused".to_owned())),
              PromptReply::Acknowledge => Ok(()),
            },
          ));
        };
        (handle, None)
      } else {
        let (sender, text) = tokio::sync::oneshot::channel();
        let handle = session
          .admit_prompt(
            main,
            prompt.input,
            Run::Interactive,
            prompt.preceding,
            Some(Box::new(move |text| {
              let _ = sender.send(text.to_owned());
            })),
            cx,
          )
          .await?;
        (handle, Some((prompt.title, text)))
      };
      let guard = placed(Placement::Admitted(PromptTicket {
        harness: session.harness().clone(),
        conversation,
        submission: handle.id(),
      }));
      drop(turn);
      if let Some((title, text)) = title {
        if let Ok(text) = text.await {
          title(&text);
        }
      }
      wake.await;
      match reply {
        PromptReply::Wait => {
          let settled = PromptReceipt(handle).completion(cx).await?;
          let _turn = InputTurn::enter(&store).await;
          drop(guard);
          Ok((true, settled))
        }
        PromptReply::Acknowledge => {
          if let Some(guard) = guard {
            tokio::spawn(async move {
              let _ = handle.wait(&BACKGROUND_CONTEXT).await;
              let _turn = InputTurn::enter(&store).await;
              drop(guard);
            });
          }
          Ok((false, Ok(())))
        }
      }
    });
    async move {
      let (waited, outcome) = run.await.map_err(SessionError::other)??;
      if waited {
        events_delivered.await;
      }
      Ok(outcome)
    }
  }

  /// # Errors
  pub fn run_hosted_command<'a>(
    &'a self,
    main: Conversation,
    command: PromptCommand,
    events_delivered: impl Future<Output = ()> + Send + 'a,
    refine_failed: impl FnOnce(&SessionCommandError) + Send + 'a,
  ) -> impl Future<Output = Result<Option<String>, SessionCommandError>> + Send + 'a {
    let cx = &BACKGROUND_CONTEXT;
    async move {
      let outcome = match command {
        PromptCommand::Session(command) => execute_session_command(self, &main, &command, cx).await,
        PromptCommand::Removed(command) => {
          execute_removed_command(&main, &command, cx).await?;
          SessionCommandOutcome::default()
        }
      };
      events_delivered.await;
      if let Some(error) = outcome.refinement_failed() {
        refine_failed(error);
      }
      if let Some(error) = outcome.error {
        return Err(error);
      }
      Ok(outcome.rule_result)
    }
  }
}

pub struct HostedCompaction {
  command: SessionCommand,
  follow_up: bool,
}

pub enum CompactSchedule<F> {
  Foreground(F),
  Background(F),
}

pub enum CompactTurn {
  Interrupt,
  Keep,
}

pub enum CompactOutcome {
  Completed,
  Skipped,
  Aborted,
  Failed(String),
}

pub trait CompactionHost: Send {
  type Admission: Send;

  fn enter(&mut self) -> impl Future<Output = Result<Self::Admission, String>> + Send;

  fn compact(
    &self,
    instructions: Option<String>,
    turn: CompactTurn,
    admission: &Self::Admission,
  ) -> impl Future<Output = CompactOutcome> + Send;

  fn events_delivered(&self) -> impl Future<Output = ()> + Send;
}

impl HostedCompaction {
  pub fn schedule(
    self,
    main: Conversation,
    busy: bool,
    reply: PromptReply,
    mut host: impl CompactionHost,
  ) -> CompactSchedule<impl Future<Output = Result<(), String>> + Send> {
    let queued = busy && self.follow_up;
    let run = async move {
      let cx = &BACKGROUND_CONTEXT;
      let turn = if queued {
        main
          .wait_for_idle(cx)
          .await
          .map_err(|error| error.to_string())?;
        CompactTurn::Keep
      } else {
        CompactTurn::Interrupt
      };
      let admission = host.enter().await?;
      let command = self.command;
      commit_session_command_echo(&main, &command, cx)
        .await
        .map_err(|error| error.to_string())?;
      let instructions = (!command.args.is_empty()).then(|| command.args.clone());
      let outcome = match host.compact(instructions, turn, &admission).await {
        CompactOutcome::Completed | CompactOutcome::Skipped | CompactOutcome::Aborted => Ok(()),
        CompactOutcome::Failed(message) => {
          match commit_session_command_failure(&main, &command, &message, cx).await {
            Ok(()) => Err(message),
            Err(commit) => Err(commit.to_string()),
          }
        }
      };
      host.events_delivered().await;
      outcome
    };
    if queued && reply == PromptReply::Acknowledge {
      CompactSchedule::Background(run)
    } else {
      CompactSchedule::Foreground(run)
    }
  }
}
