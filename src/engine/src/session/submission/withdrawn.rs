use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_durable::harness::types::{ConversationAbortOptions, InputSubmissionDraft};
use eukhe_durable::harness::{AbortSubmissionResult, Conversation, Harness, SubmissionHandle};
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::SubmissionId;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, MutexGuard};

use super::hosted::HeldInput;
use super::{Future, PromptTicket};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AbortQueue {
  Suspend,
  Send,
  Clear,
  Retry,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Replay {
  Release,
  Resume,
  Scheduled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
pub struct Withdrawn<T> {
  #[serde(default)]
  pub suspended: Vec<T>,
  #[serde(default)]
  pub held: Vec<T>,
}

impl<T> Default for Withdrawn<T> {
  fn default() -> Self {
    Self {
      suspended: Vec::new(),
      held: Vec::new(),
    }
  }
}

pub trait DeferredInput: From<HeldInput> + Send + Sync {
  fn submission(&self) -> Option<SubmissionId>;
  fn request(&self) -> Option<&str>;
  fn into_draft(self) -> InputSubmissionDraft;
}

#[derive(Default)]
pub struct InputGate(Mutex<u64>);

pub trait InputStore: Clone + Send + Sync + 'static {
  type Input: DeferredInput;
  type Guard: Send + 'static;

  fn gate(&self) -> &InputGate;
  fn paused(&self) -> bool;
  fn has_held(&self) -> bool;
  fn main(&self) -> &Conversation;
  fn harness(&self) -> &Harness;
  fn read(&self) -> Withdrawn<Self::Input>;
  fn save(&self, state: &Withdrawn<Self::Input>) -> impl Future<Output = SessionResult<()>> + Send;
  fn parked(&self, submission: SubmissionId, request: &str);
  fn replayed(&self, request: &str, ticket: PromptTicket) -> Option<Self::Guard>;
}

pub struct InputTurn<'a, S: InputStore> {
  store: &'a S,
  epoch: MutexGuard<'a, u64>,
}

impl<'a, S: InputStore> InputTurn<'a, S> {
  pub async fn enter(store: &'a S) -> Self {
    Self {
      store,
      epoch: store.gate().0.lock().await,
    }
  }

  pub async fn for_release<A>(
    store: &'a S,
    admission: impl Future<Output = A>,
  ) -> (Self, Option<A>) {
    let turn = Self::enter(store).await;
    if !store.has_held() {
      return (turn, None);
    }
    drop(turn);
    let admission = admission.await;
    (Self::enter(store).await, Some(admission))
  }

  pub(super) fn paused(&self) -> bool {
    self.store.paused()
  }

  pub(super) async fn park(&self, input: InputSubmissionDraft) -> SessionResult<()> {
    let mut state = self.store.read();
    if let Some(request) = input.request_id.as_deref() {
      if state
        .held
        .iter()
        .chain(&state.suspended)
        .any(|item| item.request() == Some(request))
      {
        return Ok(());
      }
    }
    state.held.push(HeldInput::from(input).into());
    self.store.save(&state).await
  }

  /// # Errors
  pub async fn submit(
    &self,
    input: InputSubmissionDraft,
  ) -> SessionResult<Option<SubmissionHandle>> {
    if self.paused() {
      self.park(input).await?;
      Ok(None)
    } else {
      self
        .store
        .main()
        .submit(input, &BACKGROUND_CONTEXT)
        .await
        .map(Some)
    }
  }

  /// # Errors
  pub async fn cancel(&self, request: &str) -> SessionResult<bool> {
    let mut state = self.store.read();
    let remove = |list: &mut Vec<S::Input>| {
      let before = list.len();
      list.retain(|input| input.request() != Some(request));
      list.len() != before
    };
    let held = remove(&mut state.held);
    if remove(&mut state.suspended) || held {
      self.store.save(&state).await?;
      return Ok(true);
    }
    Ok(false)
  }

  /// # Errors
  pub async fn pause(&self, inbox: Vec<S::Input>) -> SessionResult<()> {
    if inbox.is_empty() {
      return Ok(());
    }
    let mut state = self.store.read();
    let start = state.held.len();
    state.held.extend(inbox);
    self.store.save(&state).await?;
    let held = state.held.split_off(start);
    let count = held.len();
    for input in held {
      if self.withdraw(&input).await? {
        self.parked(&input);
        state.held.push(input);
      }
    }
    if state.held.len() != start + count {
      self.store.save(&state).await?;
    }
    Ok(())
  }

  fn parked(&self, input: &S::Input) {
    if let (Some(id), Some(request)) = (input.submission(), input.request()) {
      self.store.parked(id, request);
    }
  }

  async fn withdraw(&self, input: &S::Input) -> SessionResult<bool> {
    let Some(id) = input.submission() else {
      return Ok(false);
    };
    let result = self
      .store
      .harness()
      .abort_submission(id, Some(self.store.main().id()), &BACKGROUND_CONTEXT)
      .await?;
    Ok(matches!(result, AbortSubmissionResult::Aborted))
  }

  /// # Errors
  pub async fn clear(
    &self,
    inbox: Vec<S::Input>,
    select: fn(&S::Input) -> bool,
  ) -> SessionResult<Vec<S::Input>> {
    let mut cleared = Vec::new();
    for input in inbox {
      if select(&input) && self.withdraw(&input).await? {
        cleared.push(input);
      }
    }
    let mut state = self.store.read();
    let before = cleared.len();
    cleared.extend(state.suspended.extract_if(.., |input| select(input)));
    cleared.extend(state.held.extract_if(.., |input| select(input)));
    if cleared.len() != before {
      self.store.save(&state).await?;
    }
    Ok(cleared)
  }

  /// # Errors
  pub async fn abort(
    mut self,
    queue: AbortQueue,
    inbox: Vec<S::Input>,
  ) -> SessionResult<Option<Vec<S::Input>>> {
    let store = self.store;
    let mut state = store.read();
    let start = state.suspended.len();
    let count = inbox.len();
    state.suspended.extend(inbox);
    if queue != AbortQueue::Retry {
      state.suspended.append(&mut state.held);
    }
    let cleared = (queue == AbortQueue::Clear).then(|| std::mem::take(&mut state.suspended));
    store.save(&state).await?;
    if queue != AbortQueue::Clear {
      for input in &state.suspended[start..start + count] {
        self.parked(input);
      }
    }
    *self.epoch += 1;
    let epoch = *self.epoch;
    let cx = &BACKGROUND_CONTEXT;
    let aborted = store.main().abort(ConversationAbortOptions::default(), cx);
    drop(self);
    aborted.await?;
    if queue != AbortQueue::Retry {
      crate::orchestration::children::cancel_tree(store.harness(), store.main().id(), cx).await?;
    }
    if queue == AbortQueue::Send {
      let turn = InputTurn::enter(store).await;
      if epoch == *turn.epoch {
        turn.replay(Replay::Resume).await?;
      }
    }
    Ok(cleared)
  }

  /// # Errors
  pub async fn replay(&self, cause: Replay) -> SessionResult<bool> {
    if cause != Replay::Resume && self.paused() {
      return Ok(false);
    }
    self.drain(self.store.read(), cause).await
  }

  /// # Errors
  pub async fn restore(
    &self,
    mut state: Withdrawn<S::Input>,
    inbox: Vec<S::Input>,
  ) -> SessionResult<()> {
    let start = state.held.len();
    state.held.extend(inbox);
    self.store.save(&state).await?;
    for input in &state.held[start..] {
      self.parked(input);
    }
    self.drain(state, Replay::Release).await?;
    Ok(())
  }

  async fn drain(&self, mut state: Withdrawn<S::Input>, cause: Replay) -> SessionResult<bool> {
    if self.paused() {
      if cause == Replay::Resume && !state.suspended.is_empty() {
        state.suspended.append(&mut state.held);
        state.held = std::mem::take(&mut state.suspended);
        self.store.save(&state).await?;
        return Ok(true);
      }
      return Ok(cause == Replay::Resume && !state.held.is_empty());
    }
    let mut inputs = match cause {
      Replay::Release => std::mem::take(&mut state.held),
      Replay::Resume | Replay::Scheduled => std::mem::take(&mut state.suspended),
    };
    if cause == Replay::Resume {
      inputs.append(&mut state.held);
    }
    if inputs.is_empty() {
      return Ok(false);
    }
    for (done, input) in inputs.into_iter().enumerate() {
      if let Err(error) = self.resubmit(input).await {
        if done != 0 {
          let mut pending = self.store.read();
          let suspended = match cause {
            Replay::Release => 0,
            Replay::Scheduled | Replay::Resume => done.min(pending.suspended.len()),
          };
          pending.suspended.drain(..suspended);
          pending.held.drain(..done - suspended);
          self.store.save(&pending).await?;
        }
        return Err(error);
      }
    }
    self.store.save(&state).await?;
    Ok(true)
  }

  async fn resubmit(&self, input: S::Input) -> SessionResult<()> {
    if let Some(id) = input.submission() {
      if let Some(handle) = self
        .store
        .harness()
        .submission(id, &BACKGROUND_CONTEXT)
        .await?
      {
        let state = handle.status(&BACKGROUND_CONTEXT).await?.state;
        if state.entry().is_some() || state.reason() != Some("aborted") {
          return Ok(());
        }
      }
    }
    let input = input.into_draft();
    let request = input.request_id.clone();
    let handle = self.store.main().submit(input, &BACKGROUND_CONTEXT).await?;
    if let Some(request) = request {
      let ticket = PromptTicket {
        harness: self.store.harness().clone(),
        conversation: self.store.main().id(),
        submission: handle.id(),
      };
      if let Some(guard) = self.store.replayed(&request, ticket) {
        let store = self.store.clone();
        tokio::spawn(async move {
          let _ = handle.wait(&BACKGROUND_CONTEXT).await;
          let _turn = InputTurn::enter(&store).await;
          drop(guard);
        });
      }
    }
    Ok(())
  }
}
