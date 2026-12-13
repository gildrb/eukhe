//! The session input-pause surface (protocol breadth wave b8): the
//! worker arms for `acquire_session_input_pause` and
//! `release_session_input_pause` (TS daemon-mode `case
//! "acquire_session_input_pause"` / `case "release_session_input_pause"`)
//! plus the pause itself - the input-admission gate the turn runner
//! consults before it admits queued work (TS `acquireSessionInputPause`'s
//! `_sessionInputAdmissionPauses` token set).
//!
//! While any pause is held, the session's queued input (prompts, steering,
//! follow-ups) stays queued; releasing wakes the runner. A pause is leased
//! to one owner identity: reacquiring the same session with the same lease
//! key answers the existing pause id, and releasing a pause another client
//! holds answers the TS ownership error.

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
        if entry.owner_client_id != owner_client_id || entry.active_session_id != active_session_id
        {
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
    pub(crate) async fn handle_acquire_session_input_pause(
        &self,
        payload: &Value,
    ) -> CommandResult {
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
    pub(crate) async fn handle_release_session_input_pause(
        &self,
        payload: &Value,
    ) -> CommandResult {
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
            if let Err(error) = crate::worker::drain_withdrawn(
                &hosted,
                &core,
                &events,
                crate::worker::WithdrawnList::Held,
            )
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

    /// Wire shape: acquire answers `{ pauseId }`, the same lease
    /// deduplicates to the same id, a different lease mints a new one.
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

    /// Wire shape: release answers the plain TS success for an unknown
    /// id, the ownership error for a foreign client, and lifts the gate
    /// for the owner.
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

        // Unknown id: the plain TS success.
        let unknown = worker
            .dispatch(
                "release_session_input_pause",
                &json!({ "activeSessionId": "pause-session", "pauseId": "ghost", "clientId": "conn-1" }),
            )
            .await;
        assert!(unknown.success);
        assert_eq!(unknown.data, None);

        // Foreign owner: the TS ownership error.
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

        // Owner release lifts the gate.
        let released = worker
            .dispatch(
                "release_session_input_pause",
                &json!({ "activeSessionId": "pause-session", "pauseId": pause_id, "clientId": "conn-1" }),
            )
            .await;
        assert!(released.success);
        assert!(!worker.input_pauses.paused());
    }

    /// The admission gate: held pauses keep queued input queued, a release
    /// admits it again.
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
        // A foreign client's detach release does not lift the gate.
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
