use eukhe_bend::rules::owner::{self, QueueAction, QueueResult};
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::session::submission::withdrawn::{InputStore, InputTurn, Replay};
use eukhe_durable::harness::AbortSubmissionResult;
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_platform::kill_point::kill_point;
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::{TextContent, UserContent, UserContentBlock};
use serde_json::{json, Value};

use crate::worker::durable_host::bridge::{content_preview, QueuedInput, QueuedMode};
use crate::worker::durable_host::suspended::{SuspendedState, WithdrawnInput};
use crate::worker::{lock_core, CommandResult, HostedSession, RunAdmission, Worker, WorkerInputs};

fn wire_lane(value: Option<&Value>) -> Option<QueuedMode> {
  match value.and_then(Value::as_str) {
    Some("steering") => Some(QueuedMode::Steer),
    Some("followUp") => Some(QueuedMode::FollowUp),
    _ => None,
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
  Inbox,
  Held,
  Suspended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("mutate_queued_message requires mutation.type \"delete\", \"move\", or \"replace\"")]
struct UnknownMutationType;

enum Mutation {
  Delete,
  Move {
    direction: i64,
  },
  Replace {
    content: UserContent,
    text: String,
    lane: Option<QueuedMode>,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum MutationStatus {
  Applied,
  Rejected,
}

impl Mutation {
  fn parse(mutation: &Value) -> Result<Self, UnknownMutationType> {
    match mutation.get("type").and_then(Value::as_str) {
      Some("delete") => Ok(Self::Delete),
      Some("move") => Ok(Self::Move {
        direction: mutation
          .get("direction")
          .and_then(Value::as_i64)
          .unwrap_or(0),
      }),
      Some("replace") => {
        let text = mutation
          .get("text")
          .and_then(Value::as_str)
          .unwrap_or_default()
          .to_string();
        let images = crate::worker::parse_prompt_images(mutation);
        let content = if images.is_empty() {
          UserContent::Text(text.clone())
        } else {
          let mut blocks = vec![UserContentBlock::Text(TextContent::new(text.clone()))];
          blocks.extend(images.into_iter().map(UserContentBlock::Image));
          UserContent::Blocks(blocks)
        };
        Ok(Self::Replace {
          content,
          text,
          lane: wire_lane(mutation.get("lane")),
        })
      }
      _ => Err(UnknownMutationType),
    }
  }
}

impl Worker {
  pub(crate) async fn handle_mutate_queued_message(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let Some(lane) = wire_lane(payload.get("lane")) else {
      return Err(::core::convert::Into::into({
        anyhow::Error::msg("mutate_queued_message requires lane \"steering\" or \"followUp\"")
      }));
    };
    let Some(index) = payload
      .get("index")
      .and_then(Value::as_u64)
      .and_then(|index| usize::try_from(index).ok())
    else {
      return Err(::core::convert::Into::into(anyhow::Error::msg(
        "mutate_queued_message requires an index",
      )));
    };
    let expected = payload
      .get("expectedText")
      .and_then(Value::as_str)
      .unwrap_or_default();
    let Some(mutation) = payload.get("mutation") else {
      return Err(::core::convert::Into::into(anyhow::Error::msg(
        "mutate_queued_message requires a mutation",
      )));
    };
    let status = self
      .mutate_queue(&hosted, lane, index, expected, Mutation::parse(mutation)?)
      .await?;
    if status == MutationStatus::Applied {
      self.emit_action_update();
    }
    Ok(Some(json!({ "status": status })))
  }

  async fn mutate_queue(
    &self,
    hosted: &HostedSession,
    lane: QueuedMode,
    index: usize,
    expected: &str,
    mutation: Mutation,
  ) -> SessionResult<MutationStatus> {
    let _admission = RunAdmission::enter(&self.core).await;
    let inputs = WorkerInputs::new(hosted, &self.core, &self.events)?;
    let turn = InputTurn::enter(&inputs).await;
    let inbox = crate::worker::durable_host::bridge::inbox_previews(
      inputs.harness(),
      inputs.main().id(),
      &BACKGROUND_CONTEXT,
    )
    .await?;
    let mut queue: Vec<(Origin, QueuedInput)> = {
      let core = lock_core(&self.core);
      inbox
        .into_iter()
        .map(|input| (Origin::Inbox, input))
        .chain(
          core
            .suspended
            .iter()
            .map(|input| (Origin::Suspended, input.clone())),
        )
        .chain(core.held.iter().map(|input| (Origin::Held, input.clone())))
        .collect()
    };
    let positions: Vec<usize> = queue
      .iter()
      .enumerate()
      .filter(|(_, (_, input))| input.mode == lane)
      .map(|(position, _)| position)
      .collect();
    let Some(&position) = positions
      .get(index)
      .filter(|&&position| queue[position].1.text == expected)
    else {
      return Ok(MutationStatus::Rejected);
    };
    let original = queue.clone();
    match mutation {
      Mutation::Delete => {
        queue.remove(position);
      }
      Mutation::Move { direction } => {
        let target = i64::try_from(index)
          .ok()
          .and_then(|index| index.checked_add(direction))
          .and_then(|target| usize::try_from(target).ok());
        let Some(&other) = target
          .filter(|&target| target != index)
          .and_then(|target| positions.get(target))
        else {
          return Ok(MutationStatus::Rejected);
        };
        queue.swap(position, other);
      }
      Mutation::Replace {
        content,
        text,
        lane: target,
      } => {
        let (_, input) = &mut queue[position];
        input.content = content;
        input.origin = InputOrigin::User;
        input.text = if text.is_empty() {
          content_preview(&input.content)
        } else {
          text
        };
        if let Some(target) = target.filter(|target| *target != lane) {
          input.mode = target;
          let item = queue.remove(position);
          queue.push(item);
        }
      }
    }
    Self::apply_queue(&inputs, &turn, &original, queue).await
  }

  async fn apply_queue(
    inputs: &WorkerInputs,
    turn: &InputTurn<'_, WorkerInputs>,
    original: &[(Origin, QueuedInput)],
    next: Vec<(Origin, QueuedInput)>,
  ) -> SessionResult<MutationStatus> {
    let unchanged = original
      .iter()
      .zip(&next)
      .take_while(|((_, before), (_, after))| before == after)
      .count();
    let main = inputs.main();
    let stash = next[unchanged..]
      .iter()
      .filter(|(origin, _)| *origin == Origin::Inbox)
      .map(|(_, input)| WithdrawnInput::from(input));
    let mut pending = inputs.read();
    let start = pending.suspended.len();
    pending.suspended.extend(stash);
    inputs.save(&pending).await?;
    kill_point("message", "intended");
    let mut taken = std::collections::HashSet::new();
    for (origin, input) in &original[unchanged..] {
      let (Origin::Inbox, Some(id)) = (origin, input.id) else {
        continue;
      };
      let result = match inputs
        .harness()
        .abort_submission(id, Some(main.id()), &BACKGROUND_CONTEXT)
        .await?
      {
        AbortSubmissionResult::Aborted => QueueResult::Aborted,
        AbortSubmissionResult::AlreadyPlaced => QueueResult::AlreadyPlaced,
        AbortSubmissionResult::Settled => QueueResult::Settled,
        AbortSubmissionResult::NotFound => QueueResult::NotFound,
      };
      match owner::queue(result)
        .map_err(|error| SessionError::error(format!("the compiled owner core failed: {error}")))?
      {
        QueueAction::Continue => {
          taken.insert(id);
        }
        QueueAction::Reject => {
          let _ = pending.suspended.split_off(start);
          let mut restored: Vec<WithdrawnInput> = original[unchanged..]
            .iter()
            .filter_map(|(origin, input)| match (origin, input.id) {
              (Origin::Inbox, Some(id)) if taken.contains(&id) => Some(WithdrawnInput::from(input)),
              _ => None,
            })
            .collect();
          pending.suspended.append(&mut restored);
          inputs.save(&pending).await?;
          return Ok(MutationStatus::Rejected);
        }
      }
    }
    kill_point("message", "started");
    let mut state = SuspendedState::default();
    let mut inbox = Vec::new();
    for (index, (origin, input)) in next.into_iter().enumerate() {
      match origin {
        Origin::Held => state.held.push(input.into()),
        Origin::Suspended => state.suspended.push(input.into()),
        Origin::Inbox if index >= unchanged => {
          inbox.push(input.into());
        }
        Origin::Inbox => {}
      }
    }
    turn.restore(state, inbox).await?;
    kill_point("message", "finished");
    Ok(MutationStatus::Applied)
  }

  pub(crate) async fn handle_resume_queue(&self) -> CommandResult {
    let hosted = self.ready_session()?;
    let _admission = RunAdmission::enter(&self.core).await;
    let inputs = WorkerInputs::new(&hosted, &self.core, &self.events)?;
    let turn = InputTurn::enter(&inputs).await;
    if !turn.replay(Replay::Resume).await? && inputs.inbox().await?.is_empty() {
      return Err(anyhow::Error::msg("No queued work to resume"));
    }
    Ok(None)
  }
}
