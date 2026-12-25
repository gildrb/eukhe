use std::collections::HashMap;
use std::sync::Mutex;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_durable::harness::AbortSubmissionResult;
use eukhe_durable::session::SessionResult;
use serde_json::{json, Value};

use crate::worker::durable_host::bridge::{inbox_previews, QueuedInput};
use crate::worker::durable_host::suspended::WithdrawnInput;
use crate::worker::{mutate_withdrawn, CommandResult, HostedSession, Worker};

/// One held pause: the session it gates, the owning client identity, and
/// the lease key (the supervisor embeds `[connectionId, ownerClientId,
/// leaseKey]`, so a reacquire from the same connection deduplicates).
#[derive(Debug, Clone, PartialEq, Eq)]
struct InputPauseEntry {
  active_session_id: String,
  owner_client_id: String,
  lease_key: String,
}

/// The worker's pause table: pause id -> entry. Cheap to clone: the
/// table is one allocation shared by the worker and its turn runner.
#[derive(Default, Clone)]
pub(crate) struct InputPauseTable {
  pauses: std::sync::Arc<Mutex<HashMap<String, InputPauseEntry>>>,
}

/// The release outcome (TS error strings surface through the arm).
enum ReleaseOutcome {
  Released,
  Unknown,
  /// A foreign owner or session (the TS arm answers the same ownership
  /// error for both).
  OwnedByAnotherClient,
}

impl InputPauseTable {
  pub(crate) fn new() -> Self {
    Self::default()
  }

  /// Whether any pause is held (the runner's admission gate).
  pub(crate) fn paused(&self) -> bool {
    !self
      .pauses
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .is_empty()
  }

  /// `acquire_session_input_pause`: dedupe on (owner, session, lease
  /// key) - an identical lease answers its existing pause id (TS
  /// `existing[0]`), otherwise a fresh id is minted and the admission
  /// gate engages.
  fn acquire(&self, active_session_id: &str, owner_client_id: &str, lease_key: &str) -> String {
    let mut pauses = self
      .pauses
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    for (pause_id, entry) in pauses.iter() {
      if entry.active_session_id == active_session_id
        && entry.owner_client_id == owner_client_id
        && entry.lease_key == lease_key
      {
        return pause_id.clone();
      }
    }
    let pause_id = uuid::Uuid::new_v4().to_string();
    pauses.insert(
      pause_id.clone(),
      InputPauseEntry {
        active_session_id: active_session_id.to_string(),
        owner_client_id: owner_client_id.to_string(),
        lease_key: lease_key.to_string(),
      },
    );
    pause_id
  }

  /// `release_session_input_pause`: `Unknown` answers the plain TS
  /// success (an idempotent release), a foreign owner or session
  /// answers the TS ownership error, `Released` lifts the gate.
  fn release(
    &self,
    pause_id: &str,
    owner_client_id: &str,
    active_session_id: &str,
  ) -> ReleaseOutcome {
    let mut pauses = self
      .pauses
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(entry) = pauses.get(pause_id) else {
      return ReleaseOutcome::Unknown;
    };
    if entry.owner_client_id != owner_client_id || entry.active_session_id != active_session_id {
      return ReleaseOutcome::OwnedByAnotherClient;
    }
    pauses.remove(pause_id);
    ReleaseOutcome::Released
  }

  /// `detach` (and worker shutdown) drops every pause this owner holds
  /// (TS `detach` releases the client's pauses before detaching).
  fn release_all_for_owner(&self, owner_client_id: &str) -> bool {
    let mut pauses = self
      .pauses
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    let before = pauses.len();
    pauses.retain(|_, entry| entry.owner_client_id != owner_client_id);
    before != pauses.len()
  }
}

impl HostedSession {
  /// Withdraw only inputs the run has not already placed.
  pub(crate) async fn withdraw_inbox(
    &self,
    inbox: Vec<QueuedInput>,
    main_id: Option<eukhe_durable::types::ConversationId>,
  ) -> SessionResult<Vec<QueuedInput>> {
    let mut withdrawn = Vec::new();
    for input in inbox {
      if let AbortSubmissionResult::Aborted = self
        .harness()
        .abort_submission(input.id, main_id, &BACKGROUND_CONTEXT)
        .await?
      {
        withdrawn.push(input);
      }
    }
    Ok(withdrawn)
  }
}

impl Worker {
  /// `acquire_session_input_pause`: the pause id wire object `{ pauseId
  /// }`, with the dedupe on the identical lease.
  pub(crate) async fn handle_acquire_session_input_pause(&self, payload: &Value) -> CommandResult {
    self.ready()?;
    let Some(lease_key) = payload.get("leaseKey").and_then(Value::as_str) else {
      return Err(::core::convert::Into::into(anyhow::Error::msg(
        "acquire_session_input_pause requires a leaseKey",
      )));
    };
    let (active_session_id, owner_client_id) = self.pause_owner(payload);
    let pause_id = self
      .input_pauses
      .acquire(active_session_id, owner_client_id, lease_key);
    self.hold_queued_inputs().await?;
    Ok(Some(json!({ "pauseId": pause_id })))
  }

  fn pause_owner<'a>(&'a self, payload: &'a Value) -> (&'a str, &'a str) {
    let active_session_id = payload
      .get("activeSessionId")
      .and_then(Value::as_str)
      .unwrap_or(&self.config.active_session_id);
    let owner_client_id = payload
      .get("clientId")
      .and_then(Value::as_str)
      .unwrap_or_default();
    (active_session_id, owner_client_id)
  }

  /// Move the main conversation's queued inputs into the pause-held list:
  /// the pause gates input that was queued before it too (TS keeps the
  /// queue behind the admission gate), and a durable steer left in the
  /// inbox would otherwise enter the running turn at its next boundary.
  /// An input a run already placed is no longer queued and stays put.
  async fn hold_queued_inputs(&self) -> SessionResult<()> {
    let Some(hosted) = self.session.get() else {
      return Ok(());
    };
    let main = hosted.main()?;
    let inbox = inbox_previews(hosted.harness(), main.id(), &BACKGROUND_CONTEXT).await?;
    let withdrawn = hosted.withdraw_inbox(inbox, Some(main.id())).await?;
    if withdrawn.is_empty() {
      return Ok(());
    }
    mutate_withdrawn(&hosted, &self.core, &self.events, move |mut state| {
      state
        .held
        .extend(withdrawn.iter().map(WithdrawnInput::from));
      (state, ())
    })
    .await?;
    // A release that raced the withdrawal found nothing held yet.
    self.admit_held_inputs().await
  }

  /// `release_session_input_pause`: the TS outcome ladder - an unknown
  /// pause id answers the plain success, a foreign owner answers the
  /// ownership error, a correct release lifts the admission gate and
  /// admits the held inputs before it answers.
  pub(crate) async fn handle_release_session_input_pause(&self, payload: &Value) -> CommandResult {
    self.ready()?;
    let pause_id = payload
      .get("pauseId")
      .and_then(Value::as_str)
      .unwrap_or_default();
    let (active_session_id, owner_client_id) = self.pause_owner(payload);
    match self
      .input_pauses
      .release(pause_id, owner_client_id, active_session_id)
    {
      // The gate lifted: inputs held while paused admit now.
      ReleaseOutcome::Released => self.admit_held_inputs().await?,
      ReleaseOutcome::Unknown => {}
      ReleaseOutcome::OwnedByAnotherClient => {
        return Err(anyhow::anyhow!(
          "Session input pause is owned by another client: {pause_id}"
        ))
      }
    }
    Ok(None)
  }

  /// `detach` (TS worker arm): every pause this client holds on the
  /// detaching session goes with the detach.
  pub(crate) fn release_input_pauses_for_detach(&self, owner_client_id: &str) {
    // Admit the durable held list in the background once no pause remains.
    if !self.input_pauses.release_all_for_owner(owner_client_id) || self.input_pauses.paused() {
      return;
    }
    let Some(hosted) = self.session.get() else {
      return;
    };
    let core = std::sync::Arc::clone(&self.core);
    let events = std::sync::Arc::clone(&self.events);
    tokio::spawn(async move {
      if let Err(error) =
        crate::worker::drain_withdrawn(&hosted, &core, &events, crate::worker::WithdrawnList::Held)
          .await
      {
        eprintln!("eukhe-daemon worker: resuming paused inputs failed: {error}");
      }
    });
  }

  /// Admit the held inputs now, once no pause remains.
  async fn admit_held_inputs(&self) -> SessionResult<()> {
    if self.input_pauses.paused() {
      return Ok(());
    }
    let Some(hosted) = self.session.get() else {
      return Ok(());
    };
    crate::worker::drain_withdrawn(
      &hosted,
      &self.core,
      &self.events,
      crate::worker::WithdrawnList::Held,
    )
    .await
    .map(|_| ())
  }
}

#[cfg(test)]
#[path = "session_input_pause_tests.rs"]
mod tests;
