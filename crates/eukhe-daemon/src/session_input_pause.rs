use std::collections::HashMap;
use std::sync::Mutex;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_durable::harness::AbortSubmissionResult;
use eukhe_durable::session::SessionResult;
use serde_json::{json, Value};

use crate::worker::durable_host::bridge::{inbox_previews, QueuedInput};
use crate::worker::durable_host::suspended::WithdrawnInput;
use crate::worker::{mutate_withdrawn, CommandResult, HostedSession, Worker};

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
  Released,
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
    pauses.remove(pause_id);
    ReleaseOutcome::Released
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

impl HostedSession {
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
  pub(crate) async fn handle_acquire_session_input_pause(&self, payload: &Value) -> CommandResult {
    self.ready()?;
    let lease_key = payload
      .get("leaseKey")
      .and_then(Value::as_str)
      .ok_or_else(|| anyhow::Error::msg("acquire_session_input_pause requires a leaseKey"))?;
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
    self.admit_held_inputs().await
  }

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

  pub(crate) fn release_input_pauses_for_detach(&self, owner_client_id: &str) {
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
mod tests {
  use super::*;
  use serde_json::json;
  use std::sync::Arc;

  async fn created_worker() -> Arc<Worker> {
    let dir = std::env::temp_dir().join(format!("pa-worker-pause-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = crate::worker::WorkerConfig {
      socket_path: dir.join("worker.sock"),
      supervisor_socket_path: std::path::PathBuf::new(),
      token: "token".to_string(),
      worker_instance_id: String::new(),
      active_session_id: "pause-session".to_string(),
      agent_dir: dir.join("agent"),
      recovery_journal_path: dir.join("recovery.jsonl"),
      script: Some(json!({ "responses": ["ack"] })),
    };
    let worker = Arc::new(Worker::new(config, None));
    let created = worker
      .dispatch(
        "create",
        &json!({ "noSession": true, "cwd": "/tmp", "name": "pauses" }),
      )
      .await;
    assert!(created.success, "create failed: {created:?}");
    worker
  }

  #[tokio::test]
  async fn acquire_dedupes_on_the_lease_key() {
    let worker = created_worker().await;
    let first = worker
      .dispatch(
        "acquire_session_input_pause",
        &json!({
            "activeSessionId": "pause-session",
            "leaseKey": "[\"conn-1\",\"owner\",\"lease-1\"]",
            "clientId": "conn-1",
        }),
      )
      .await;
    assert!(first.success, "{first:?}");
    let pause_id = first.data.unwrap()["pauseId"].clone();
    assert!(pause_id.as_str().is_some_and(|id| !id.is_empty()));

    let again = worker
      .dispatch(
        "acquire_session_input_pause",
        &json!({
            "activeSessionId": "pause-session",
            "leaseKey": "[\"conn-1\",\"owner\",\"lease-1\"]",
            "clientId": "conn-1",
        }),
      )
      .await;
    assert_eq!(again.data.unwrap()["pauseId"], pause_id);

    let other = worker
      .dispatch(
        "acquire_session_input_pause",
        &json!({
            "activeSessionId": "pause-session",
            "leaseKey": "[\"conn-1\",\"owner\",\"lease-2\"]",
            "clientId": "conn-1",
        }),
      )
      .await;
    assert_ne!(other.data.unwrap()["pauseId"], pause_id);
  }

  #[tokio::test]
  async fn release_answers_the_ts_outcome_ladder() {
    let worker = created_worker().await;
    let acquire = worker
      .dispatch(
        "acquire_session_input_pause",
        &json!({ "activeSessionId": "pause-session", "leaseKey": "k", "clientId": "conn-1" }),
      )
      .await;
    let pause_id = acquire.data.unwrap()["pauseId"]
      .as_str()
      .unwrap()
      .to_string();
    assert!(worker.input_pauses.paused());

    let unknown = worker
      .dispatch(
        "release_session_input_pause",
        &json!({ "activeSessionId": "pause-session", "pauseId": "ghost", "clientId": "conn-1" }),
      )
      .await;
    assert!(unknown.success);
    assert_eq!(unknown.data, None);

    let foreign = worker
      .dispatch(
        "release_session_input_pause",
        &json!({ "activeSessionId": "pause-session", "pauseId": pause_id, "clientId": "conn-2" }),
      )
      .await;
    assert!(!foreign.success);
    assert_eq!(
      foreign.error.as_deref(),
      Some(format!("Session input pause is owned by another client: {pause_id}").as_str())
    );

    let released = worker
      .dispatch(
        "release_session_input_pause",
        &json!({ "activeSessionId": "pause-session", "pauseId": pause_id, "clientId": "conn-1" }),
      )
      .await;
    assert!(released.success);
    assert!(!worker.input_pauses.paused());
  }

  #[tokio::test]
  async fn the_gate_holds_queued_input_until_released() {
    let worker = created_worker().await;
    worker
      .dispatch(
        "acquire_session_input_pause",
        &json!({ "activeSessionId": "pause-session", "leaseKey": "k", "clientId": "conn-1" }),
      )
      .await;
    assert!(worker.input_pauses.paused());
    worker.release_input_pauses_for_detach("conn-1");
    assert!(!worker.input_pauses.paused());
    worker
      .dispatch(
        "acquire_session_input_pause",
        &json!({ "activeSessionId": "pause-session", "leaseKey": "k", "clientId": "conn-1" }),
      )
      .await;
    worker.release_input_pauses_for_detach("conn-2");
    assert!(worker.input_pauses.paused());
  }
}
