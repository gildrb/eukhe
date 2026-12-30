use std::collections::HashMap;
use std::sync::Mutex;

use eukhe_core::session::submission::withdrawn::{InputTurn, Replay};
use eukhe_durable::session::SessionResult;
use serde_json::{json, Value};

use crate::worker::{CommandResult, RunAdmission, Worker, WorkerInputs};

#[derive(Debug, Clone, PartialEq, Eq)]
struct InputPauseEntry {
  active_session_id: String,
  owner_client_id: String,
  lease_key: String,
}

#[derive(Default, Clone)]
pub(crate) struct InputPauseTable {
  pauses: std::sync::Arc<Mutex<HashMap<String, InputPauseEntry>>>,
}

enum ReleaseOutcome {
  Released(String, InputPauseEntry),
  Unknown,
  OwnedByAnotherClient,
}

impl InputPauseTable {
  pub(crate) fn new() -> Self {
    Self::default()
  }

  pub(crate) fn paused(&self) -> bool {
    !self
      .pauses
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .is_empty()
  }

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
    match pauses.remove_entry(pause_id) {
      Some((id, lease)) => ReleaseOutcome::Released(id, lease),
      None => ReleaseOutcome::Unknown,
    }
  }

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

impl Worker {
  pub(crate) async fn handle_acquire_session_input_pause(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let Some(lease_key) = payload.get("leaseKey").and_then(Value::as_str) else {
      return Err(::core::convert::Into::into(anyhow::Error::msg(
        "acquire_session_input_pause requires a leaseKey",
      )));
    };
    let (active_session_id, owner_client_id) = self.pause_owner(payload);
    let inputs = WorkerInputs::new(&hosted, &self.core, &self.events)?;
    let turn = InputTurn::enter(&inputs).await;
    let inbox = inputs.inbox().await?;
    turn.pause(inbox).await?;
    let pause_id = self
      .input_pauses
      .acquire(active_session_id, owner_client_id, lease_key);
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

  pub(crate) async fn handle_release_session_input_pause(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let pause_id = payload
      .get("pauseId")
      .and_then(Value::as_str)
      .unwrap_or_default();
    let (active_session_id, owner_client_id) = self.pause_owner(payload);
    let inputs = WorkerInputs::new(&hosted, &self.core, &self.events)?;
    let (turn, _admission) = InputTurn::for_release(&inputs, RunAdmission::enter(&self.core)).await;
    match self
      .input_pauses
      .release(pause_id, owner_client_id, active_session_id)
    {
      ReleaseOutcome::Unknown => {}
      ReleaseOutcome::Released(id, lease) => {
        if let Err(error) = turn.replay(Replay::Release).await {
          if payload.get("detached") != Some(&Value::Bool(true)) {
            self
              .input_pauses
              .pauses
              .lock()
              .unwrap_or_else(std::sync::PoisonError::into_inner)
              .insert(id, lease);
          }
          return Err(error.into());
        }
      }
      ReleaseOutcome::OwnedByAnotherClient => {
        return Err(anyhow::anyhow!(
          "Session input pause is owned by another client: {pause_id}"
        ))
      }
    }
    Ok(None)
  }

  pub(crate) async fn release_input_pauses_for_detach(
    &self,
    owner_client_id: &str,
  ) -> SessionResult<()> {
    let Some(hosted) = self.session.get() else {
      self.input_pauses.release_all_for_owner(owner_client_id);
      return Ok(());
    };
    let inputs = WorkerInputs::new(&hosted, &self.core, &self.events)?;
    let (turn, _admission) = InputTurn::for_release(&inputs, RunAdmission::enter(&self.core)).await;
    if self.input_pauses.release_all_for_owner(owner_client_id) {
      turn.replay(Replay::Release).await?;
    }
    Ok(())
  }
}

#[cfg(test)]
mod tests;
