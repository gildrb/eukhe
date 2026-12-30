use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_durable::harness::types::InputSubmissionDraft;
use eukhe_durable::session::SessionError;

use super::withdrawn::{InputStore, InputTurn};
use super::Future;
use crate::orchestration::children::{RunPause, Wake};

#[derive(Debug, thiserror::Error)]
#[error("Agent messaging is paused")]
pub struct AgentMessagingPaused;

pub enum QueueSource<T> {
  User,
  Agent(T),
}

pub enum QueueReply<T> {
  Queued,
  Agent(T),
  Held,
}

/// # Errors
pub async fn prepare_agent<T, E: From<AgentMessagingPaused>>(
  paused: bool,
  prepare: impl FnOnce() -> Result<T, E>,
  record_child_reply: impl AsyncFnOnce(&T),
) -> Result<T, E> {
  if paused {
    return Err(AgentMessagingPaused.into());
  }
  let delivery = prepare()?;
  record_child_reply(&delivery).await;
  Ok(delivery)
}

impl<T> QueueSource<T> {
  /// # Errors
  pub async fn deliver<G: Send, S: InputStore, E: From<AgentMessagingPaused>, W>(
    self,
    store: &S,
    input: InputSubmissionDraft,
    admission: G,
    agent_paused: impl FnOnce() -> bool,
    admission_error: impl FnOnce(SessionError) -> E,
    heard: impl FnOnce(Wake) -> W,
  ) -> Result<QueueReply<T>, E>
  where
    W: Future<Output = ()>,
  {
    let turn = InputTurn::enter(store).await;
    if matches!(self, Self::Agent(_)) && agent_paused() {
      return Err(AgentMessagingPaused.into());
    }
    let submitted = turn.submit(input).await.map_err(admission_error)?;
    drop(turn);
    drop(admission);
    if submitted.is_none() {
      return Ok(match self {
        Self::User => QueueReply::Queued,
        Self::Agent(_) => QueueReply::Held,
      });
    }
    Ok(match self {
      Self::User => {
        heard(Wake::Wakes).await;
        QueueReply::Queued
      }
      Self::Agent(receipt) => {
        heard(Wake::Waits).await;
        QueueReply::Agent(receipt)
      }
    })
  }
}

pub async fn heard(pause: &RunPause, wake: Wake, missed: impl FnOnce(SessionError)) -> bool {
  let was_paused = wake == Wake::Wakes && pause.view().paused;
  if let Err(error) = pause.message(wake, &BACKGROUND_CONTEXT).await {
    missed(error);
  }
  was_paused && !pause.view().paused
}
