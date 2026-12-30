use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_durable::harness::types::InputSubmissionDraft;
use eukhe_durable::harness::{Conversation, SubmissionHandle};
use eukhe_durable::session::{SessionError, SessionResult};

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

/// # Errors
pub fn submit_input<G: Send>(
  conversation: &Conversation,
  input: InputSubmissionDraft,
  admission: G,
  cx: &Context,
) -> impl Future<Output = SessionResult<SubmissionHandle>> + Send {
  let pending = conversation.submit(input, cx);
  async move {
    let submitted = pending.await;
    drop(admission);
    submitted
  }
}

impl<T> QueueSource<T> {
  /// # Errors
  pub async fn deliver<G: Send, E, W>(
    self,
    paused: bool,
    hold: impl Future<Output = Result<(), E>>,
    enter: impl Future<Output = Result<(G, Conversation, InputSubmissionDraft), E>>,
    admission_error: impl FnOnce(SessionError) -> E,
    heard: impl FnOnce(Wake) -> W,
  ) -> Result<QueueReply<T>, E>
  where
    W: Future<Output = ()>,
  {
    if paused {
      hold.await?;
      return Ok(match self {
        Self::User => QueueReply::Queued,
        Self::Agent(_) => QueueReply::Held,
      });
    }
    {
      let (admission, main, input) = enter.await?;
      submit_input(&main, input, admission, &BACKGROUND_CONTEXT)
        .await
        .map_err(admission_error)?;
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
