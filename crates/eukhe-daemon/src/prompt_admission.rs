//! The prompt-admission surface (protocol breadth wave b9): the
//! supervisor's cancellation registry for `prompt` / `prompt_and_wait`
//! (TS `SupervisorPromptAdmission` + the `cancel_prompt_admission`
//! supervisor arm) and the worker-side admission bookkeeping the
//! forwarded cancellations read (TS daemon-mode `promptAdmissions`).
//!
//! The lifecycle: a prompt carrying `admissionId` registers at dispatch
//! (the TS parse-time registration; duplicates and empty ids answer the
//! TS parse errors), the route rewrites the admission id to a
//! supervisor-scoped one (`supervisor-admission:<uuid>`) and records the
//! worker. The reservation clears on every route exit. `cancel_prompt_admission`
//! answers the TS status ladder - `unknown` for an unregistered id,
//! `cancelled` for a waiting admission (aborting the in-flight prompt
//! with the TS `Prompt admission was cancelled.` failure), `owned` for a
//! committed one, and the worker's status for a cancellation racing a
//! live route. A `cancelOwned` cancel answers only what it did (see
//! [`Worker::handle_cancel_prompt_admission`]): it never answers `owned`
//! unless it withdrew the prompt or aborted its run, and it never waits
//! behind a closed run gate.

use std::collections::{
    hash_map::{Entry, OccupiedEntry},
    HashMap,
};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::backpressure::RouteAdmission;
use crate::protocol::{local_reply, response_failure, response_success};
use crate::supervisor::{client_command_payload, client_route, Supervisor, ROUTE_TIMEOUT_MS};
use crate::worker::{CommandResult, Worker};

/// A cancellation can be forwarded only once the route has a worker.
#[derive(Clone)]
enum PromptAdmission {
    Waiting,
    Routed {
        worker_id: String,
        token: uuid::Uuid,
    },
    Owned,
    Cancelled,
}

impl PromptAdmission {
    fn cancel(&mut self) -> Self {
        if matches!(self, Self::Waiting) {
            *self = Self::Cancelled;
        }
        self.clone()
    }

    /// The caller may have reused its public id while the worker answered.
    fn record_cancel(&mut self, token: uuid::Uuid, status: Option<&str>) {
        if matches!(self, Self::Routed { token: current, .. } if *current == token) {
            match status {
                Some("owned") => *self = Self::Owned,
                Some("cancelled") => *self = Self::Cancelled,
                Some(_) | None => {}
            }
        }
    }
}

/// The TS admission key: session + public admission id.
fn prompt_admission_key(active_session_id: &str, admission_id: &str) -> String {
    format!("{active_session_id}\u{0}{admission_id}")
}

/// Why a prompt admission id was not registered (the TS parse-time
/// errors).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum AdmissionRegisterError {
    #[error("admissionId must not be empty")]
    EmptyAdmissionId,
    #[error("admissionId must not contain NUL")]
    NulInAdmissionId,
    #[error("Prompt admission requires string activeSessionId and admissionId")]
    MissingSession,
    #[error("activeSessionId must not contain NUL")]
    NulInSessionId,
    #[error("Prompt admission id is already in use: {admission_id}")]
    InUse { admission_id: String },
}

/// The reservation lasts until the route returns or its future is dropped.
pub(crate) struct PromptRoute<'a> {
    table: &'a PromptAdmissionTable,
    key: String,
    active_session_id: &'a str,
    admission_id: &'a str,
}

impl Drop for PromptRoute<'_> {
    fn drop(&mut self) {
        self.table.remove(&self.key);
    }
}

/// The per-connection admission registry.
#[derive(Default)]
pub(crate) struct PromptAdmissionTable {
    admissions: Mutex<HashMap<String, PromptAdmission>>,
}

impl PromptAdmissionTable {
    pub(crate) fn register_prompt<'a>(
        &'a self,
        command: &'a eukhe_types::daemon::DaemonCommand,
    ) -> Result<Option<PromptRoute<'a>>, AdmissionRegisterError> {
        use eukhe_types::daemon::DaemonCommand;
        let (DaemonCommand::Prompt {
            active_session_id,
            input,
            rest,
            ..
        }
        | DaemonCommand::PromptAndWait {
            active_session_id,
            input,
            rest,
            ..
        }) = command
        else {
            return Ok(None);
        };
        let Some(admission_id) = input
            .admission_id
            .as_deref()
            .or_else(|| rest.get("admissionId").and_then(Value::as_str))
        else {
            return Ok(None);
        };
        Ok(Some(PromptRoute {
            table: self,
            key: self.register(active_session_id, admission_id)?,
            active_session_id,
            admission_id,
        }))
    }

    /// The TS parse-time registration: a `prompt/prompt_and_wait` carrying
    /// an `admissionId` reserves it (duplicates answer the TS error).
    fn register(
        &self,
        active_session_id: &str,
        admission_id: &str,
    ) -> Result<String, AdmissionRegisterError> {
        // The TS checks in order: the empty admission id answers its own
        // error, then a missing session selector answers the generic one.
        if admission_id.is_empty() {
            return Err(AdmissionRegisterError::EmptyAdmissionId);
        }
        // The registry key joins its halves with NUL, so a NUL in either
        // half makes the separator ambiguous: an admission id carrying NUL
        // forges the stale-id cancel's NUL-prefixed suffix match, and a
        // session id carrying NUL forges a different half-split of the
        // same exact key. Registered halves stay NUL-free, so every key
        // carries exactly one NUL and both lookups are unambiguous.
        if admission_id.contains('\0') {
            return Err(AdmissionRegisterError::NulInAdmissionId);
        }
        if active_session_id.is_empty() {
            return Err(AdmissionRegisterError::MissingSession);
        }
        if active_session_id.contains('\0') {
            return Err(AdmissionRegisterError::NulInSessionId);
        }
        let key = prompt_admission_key(active_session_id, admission_id);
        let mut admissions = self
            .admissions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Entry::Vacant(slot) = admissions.entry(key) else {
            return Err(AdmissionRegisterError::InUse {
                admission_id: admission_id.to_owned(),
            });
        };
        let key = slot.key().clone();
        slot.insert(PromptAdmission::Waiting);
        Ok(key)
    }

    fn with<R>(&self, key: &str, f: impl FnOnce(&PromptAdmission) -> R) -> Option<R> {
        let admissions = self
            .admissions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        admissions.get(key).map(f)
    }

    fn update<R>(&self, key: &str, f: impl FnOnce(&mut PromptAdmission) -> R) -> Option<R> {
        let mut admissions = self
            .admissions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        admissions.get_mut(key).map(f)
    }

    /// Move one admission under a new key (the stale-active-id rebind: a
    /// cancellation addresses the admission by the session id the client
    /// currently holds). Returns whether the admission now lives at `to`:
    /// a missing source is a settled admission and an occupied
    /// destination stays intact (overwriting would lose a concurrent
    /// prompt's record), so on `false` the caller keeps addressing the
    /// entry where it is.
    fn rekey(&self, from: &str, to: &str) -> bool {
        if from == to {
            return true;
        }
        let mut admissions = self
            .admissions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if admissions.contains_key(to) {
            return false;
        }
        match admissions.remove(from) {
            Some(admission) => {
                admissions.insert(to.to_string(), admission);
                true
            }
            None => false,
        }
    }

    fn cancel(&self, key: String) -> Option<(String, PromptAdmission)> {
        self.update(&key, PromptAdmission::cancel)
            .map(|state| (key, state))
    }

    /// Repeated replacements can leave only the public id. Select and cancel
    /// under one lock so a second session cannot make the match ambiguous.
    fn cancel_sole(&self, admission_id: &str) -> Option<(String, PromptAdmission)> {
        let mut admissions = self
            .admissions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut matches = admissions.iter_mut().filter(|(key, _)| {
            key.split_once('\0')
                .is_some_and(|(_, id)| id == admission_id)
        });
        let (key, state) = matches.next()?;
        matches
            .next()
            .is_none()
            .then(|| (key.clone(), state.cancel()))
    }

    fn remove(&self, key: &str) {
        self.admissions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(key);
    }

    /// The disconnect cleanup (TS `cancelWaitingPromptAdmissionsForClient`):
    /// every waiting admission cancels so its in-flight prompt fails.
    pub(crate) fn cancel_all_waiting(&self) {
        let mut admissions = self
            .admissions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for admission in admissions.values_mut() {
            if matches!(
                admission,
                PromptAdmission::Waiting | PromptAdmission::Routed { .. }
            ) {
                *admission = PromptAdmission::Cancelled;
            }
        }
    }
}

impl Supervisor {
    /// Resolve a reserved prompt, then publish the cancellation target atomically.
    pub(crate) async fn route_prompt_with_admission(
        self: &Arc<Self>,
        mut route: PromptRoute<'_>,
        command: &eukhe_types::daemon::DaemonCommand,
        client_id: &str,
        attached: &Arc<crate::supervisor::subscribers::ClientSubscriptions>,
        command_id: String,
        type_name: String,
    ) -> (Vec<Value>, bool) {
        let active_session_id = route.active_session_id;
        let table = route.table;
        if table.with(&route.key, |state| {
            matches!(state, PromptAdmission::Cancelled)
        }) == Some(true)
        {
            return Self::admission_failure(
                &command_id,
                &type_name,
                "Prompt admission was cancelled.",
            );
        }
        let (timeout, admission) = client_route(command);
        // Resolve the session (the generic route's wake-aware resolution).
        let mut rebound_to: Option<String> = None;
        let resident = match self.registry.resolve(active_session_id).await {
            Ok(resident) => resident,
            Err(_) => {
                // The stale-active-id rebind (the generic route's
                // seam): the admission id stays the client's
                // idempotency key across the rebind - the prompt
                // failed before it reached any worker, so routing it
                // once to the session's current resident delivers
                // it exactly once.
                if let Some(resident) = self.binding_target(active_session_id).await {
                    let current = self
                        .rebind_connection(active_session_id, &resident, attached)
                        .await;
                    // The admission follows the rebind: a
                    // cancellation by the advertised current id
                    // must find the in-flight admission.
                    let rekeyed = prompt_admission_key(&current, route.admission_id);
                    if table.rekey(&route.key, &rekeyed) {
                        route.key = rekeyed;
                    }
                    rebound_to = Some(current);
                    resident
                } else {
                    let message = format!("Unknown active session: {active_session_id}");
                    return Self::admission_failure(&command_id, &type_name, &message);
                }
            }
        };
        let token = uuid::Uuid::new_v4();
        let bound = table.update(&route.key, |state| {
            if matches!(state, PromptAdmission::Cancelled) {
                return false;
            }
            *state = PromptAdmission::Routed {
                worker_id: resident.worker_id.clone(),
                token,
            };
            true
        });
        if bound != Some(true) {
            return Self::admission_failure(
                &command_id,
                &type_name,
                "Prompt admission was cancelled.",
            );
        }
        let (command_type, mut payload) = match client_command_payload(command, client_id) {
            Ok(payload) => payload,
            Err(error) => {
                return Self::admission_failure(&command_id, &type_name, &error.to_string())
            }
        };
        payload["admissionId"] = Value::String(format!("supervisor-admission:{token}"));
        // A rebind retargets the routed frame to the session's current id.
        if let Some(current) = &rebound_to {
            payload["activeSessionId"] = json!(current);
        }
        // The replacement-aware route: a prompt aimed at a worker being
        // replaced waits out the replay inside its own budget instead of
        // bouncing off the worker's require-created gate, and a send that
        // provably never left the supervisor retries on the next
        // connection - the admission id stays the idempotency key, so the
        // prompt still lands exactly once (the generic client route's
        // contract). A `prompt_and_wait` is a watch: no in-flight permit,
        // and it ends with its requester.
        let routed =
            self.route_command_ready_typed(&resident, command_type, payload, timeout, admission);
        let Some(response) = attached.unless_requester_gone(routed, admission).await else {
            return (Vec::new(), false);
        };
        let mut response = match response {
            Ok(response) => response,
            Err(error) => {
                return Self::admission_failure(&command_id, &type_name, &error.to_string())
            }
        };
        // The worker has settled. Release the reservation before publishing its response.
        drop(route);
        response.id = Some(command_id);
        local_reply(&response)
    }

    /// `cancel_prompt_admission` (the TS supervisor arm): the status
    /// ladder, with the worker forward for a cancellation racing a live
    /// prompt route.
    pub(crate) async fn handle_cancel_prompt_admission(
        self: &Arc<Self>,
        table: &PromptAdmissionTable,
        active_session_id: &str,
        admission_id: &str,
        cancel_owned: Option<bool>,
        command_id: &str,
        type_name: &str,
    ) -> (Vec<Value>, bool) {
        let target = match table.cancel(prompt_admission_key(active_session_id, admission_id)) {
            Some(target) => Some(target),
            None => self
                .binding_target(active_session_id)
                .await
                .and_then(|resident| {
                    table.cancel(prompt_admission_key(&resident.worker_id, admission_id))
                })
                .or_else(|| table.cancel_sole(admission_id)),
        };
        match target {
            None => Self::admission_status(command_id, type_name, "unknown"),
            Some((_, PromptAdmission::Waiting | PromptAdmission::Cancelled)) => {
                Self::admission_status(command_id, type_name, "cancelled")
            }
            Some((_, PromptAdmission::Owned)) => {
                Self::admission_status(command_id, type_name, "owned")
            }
            Some((key, PromptAdmission::Routed { worker_id, token })) => {
                let Some(resident) = self.registry.get(&worker_id).await else {
                    return Self::admission_status(command_id, type_name, "cancelled");
                };
                let mut payload = json!({
                    "activeSessionId": worker_id,
                    "admissionId": format!("supervisor-admission:{token}"),
                });
                if cancel_owned == Some(true) {
                    payload["cancelOwned"] = json!(true);
                }
                let mut response = match self
                    .route_command_typed(
                        &resident,
                        "cancel_prompt_admission",
                        payload,
                        ROUTE_TIMEOUT_MS,
                        RouteAdmission::SupervisorInternal,
                    )
                    .await
                {
                    Ok(response) => response,
                    Err(error) => {
                        return Self::admission_failure(command_id, type_name, &error.to_string())
                    }
                };
                let status = response
                    .data
                    .as_ref()
                    .and_then(|data| data.get("status"))
                    .and_then(Value::as_str);
                table.update(&key, |state| state.record_cancel(token, status));
                response.id = Some(command_id.to_string());
                local_reply(&response)
            }
        }
    }

    fn admission_failure(command_id: &str, type_name: &str, error: &str) -> (Vec<Value>, bool) {
        local_reply(&response_failure(Some(command_id), type_name, error, None))
    }

    fn admission_status(command_id: &str, type_name: &str, status: &str) -> (Vec<Value>, bool) {
        local_reply(&response_success(
            Some(command_id),
            type_name,
            Some(json!({ "status": status })),
        ))
    }
}

// ---------------------------------------------------------------------------
// Worker side
// ---------------------------------------------------------------------------

/// One prompt admission on the worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorkerAdmission {
    /// Registered; the prompt has not committed.
    Waiting,
    /// Committed; the prompt has not started on what it becomes (it may
    /// wait at a closed run gate). A `cancelOwned` cancel withdraws it here.
    Committed,
    /// Starting as its submission or its held input; a `cancelOwned` cancel
    /// waits for which.
    Starting,
    /// Queued as this durable submission (its request id is the admission
    /// id).
    Admitted(eukhe_durable::types::SubmissionId),
    /// Parked in the held inputs by an input-pause lease (its request id is
    /// the admission id).
    Held,
    /// Running as a typed session command or a `/budget` toggle.
    Command,
}

/// Cancellation scopes differ at the commit boundary.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CancelScope {
    Waiting,
    Owned,
}

/// The cancellation's immediate answer or the exact work left to withdraw.
#[derive(Debug, PartialEq, Eq)]
enum Cancellation {
    Unknown,
    Cancelled,
    Owned,
    Ran,
    Admitted(Arc<str>, eukhe_durable::types::SubmissionId),
    Held(Arc<str>),
}

#[derive(Default)]
struct Registry {
    admissions: Mutex<HashMap<Arc<str>, WorkerAdmission>>,
    changed: tokio::sync::Notify,
}

#[derive(Default, Clone)]
pub(crate) struct WorkerAdmissions(Arc<Registry>);

impl WorkerAdmissions {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Arc<str>, WorkerAdmission>> {
        self.0
            .admissions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn register(&self, admission_id: &str) -> PendingAdmission {
        let id = Arc::<str>::from(admission_id);
        let mut admissions = self.lock();
        // Equal keys retain the old allocation on insert. A replacement needs
        // its own identity so an old completion cannot clear the new prompt.
        match admissions.entry(Arc::clone(&id)) {
            Entry::Vacant(slot) => {
                slot.insert(WorkerAdmission::Waiting);
            }
            Entry::Occupied(slot) => {
                slot.remove();
                admissions.insert(Arc::clone(&id), WorkerAdmission::Waiting);
                drop(admissions);
                self.0.changed.notify_waiters();
            }
        }
        PendingAdmission {
            admissions: self.clone(),
            id,
        }
    }

    /// Reused ids compare equal by content; only the original allocation owns a transition.
    fn current<R>(
        &self,
        id: &Arc<str>,
        change: impl FnOnce(OccupiedEntry<'_, Arc<str>, WorkerAdmission>) -> R,
    ) -> Option<R> {
        let mut admissions = self.lock();
        let Entry::Occupied(slot) = admissions.entry(Arc::clone(id)) else {
            return None;
        };
        Arc::ptr_eq(slot.key(), id).then(|| change(slot))
    }

    async fn cancel(&self, id: &str, scope: CancelScope) -> Cancellation {
        let mut starting = None;
        loop {
            // Subscribe before checking; the submission can land before the await.
            let changed = self.0.changed.notified();
            {
                let mut admissions = self.lock();
                let Some((key, state)) = admissions.get_key_value(id) else {
                    return Cancellation::Unknown;
                };
                if starting
                    .as_ref()
                    .is_some_and(|prior| !Arc::ptr_eq(prior, key))
                {
                    return Cancellation::Unknown;
                }
                match (state, scope) {
                    (WorkerAdmission::Waiting, CancelScope::Waiting | CancelScope::Owned)
                    | (WorkerAdmission::Committed, CancelScope::Owned) => {
                        admissions.remove(id);
                        return Cancellation::Cancelled;
                    }
                    (
                        WorkerAdmission::Committed
                        | WorkerAdmission::Starting
                        | WorkerAdmission::Command
                        | WorkerAdmission::Held
                        | WorkerAdmission::Admitted(_),
                        CancelScope::Waiting,
                    ) => return Cancellation::Owned,
                    (WorkerAdmission::Command, CancelScope::Owned) => return Cancellation::Ran,
                    (WorkerAdmission::Held, CancelScope::Owned) => {
                        return Cancellation::Held(Arc::clone(key))
                    }
                    (WorkerAdmission::Admitted(submission), CancelScope::Owned) => {
                        return Cancellation::Admitted(Arc::clone(key), *submission);
                    }
                    (WorkerAdmission::Starting, CancelScope::Owned) => {
                        starting = Some(Arc::clone(key));
                    }
                }
            }
            changed.await;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("Prompt admission was cancelled.")]
pub(crate) struct AdmissionCancelled;

/// The prompt owns cleanup even while a budget check is suspended.
pub(crate) struct PendingAdmission {
    admissions: WorkerAdmissions,
    id: Arc<str>,
}

impl PendingAdmission {
    pub(crate) fn commit(self) -> Result<CommittedAdmission, AdmissionCancelled> {
        self.advance(WorkerAdmission::Waiting, WorkerAdmission::Committed)?;
        Ok(CommittedAdmission(self))
    }

    fn advance(
        &self,
        from: WorkerAdmission,
        next: WorkerAdmission,
    ) -> Result<(), AdmissionCancelled> {
        let changed = self.admissions.current(&self.id, |mut slot| {
            let state = slot.get_mut();
            if *state != from {
                return Err(AdmissionCancelled);
            }
            *state = next;
            Ok(())
        });
        changed.unwrap_or(Err(AdmissionCancelled))
    }

    /// After durable placement succeeds only a replacement can have taken the slot.
    fn placed(&self, next: WorkerAdmission) {
        self.admissions.current(&self.id, |mut slot| {
            *slot.get_mut() = next;
        });
        self.admissions.0.changed.notify_waiters();
    }
}

impl Drop for PendingAdmission {
    fn drop(&mut self) {
        let removed = self.admissions.current(&self.id, |slot| {
            if *slot.get() == WorkerAdmission::Held {
                WorkerAdmission::Held
            } else {
                slot.remove()
            }
        });
        if removed == Some(WorkerAdmission::Starting) {
            self.admissions.0.changed.notify_waiters();
        }
    }
}

pub(crate) struct CommittedAdmission(PendingAdmission);

impl CommittedAdmission {
    pub(crate) fn start(&mut self) -> Result<(), AdmissionCancelled> {
        self.0
            .advance(WorkerAdmission::Committed, WorkerAdmission::Starting)
    }

    pub(crate) fn command(&mut self) -> Result<(), AdmissionCancelled> {
        self.0
            .advance(WorkerAdmission::Committed, WorkerAdmission::Command)
    }

    /// The settlement task takes the guard along with the submission.
    pub(crate) fn admitted(self, submission: eukhe_durable::types::SubmissionId) -> Self {
        self.0.placed(WorkerAdmission::Admitted(submission));
        self
    }

    /// The held record outlives the prompt and leaves through withdrawal.
    pub(crate) fn held(self) {
        self.0.placed(WorkerAdmission::Held);
    }
}

impl Worker {
    /// `cancel_prompt_admission` (the worker arm the supervisor forwards
    /// to): the TS status ladder over the worker's registry. A plain cancel
    /// stops a waiting admission (`cancelled`) and answers `owned` for a
    /// committed one. A `cancelOwned` cancel answers what it did:
    /// `cancelled` when the prompt never runs (it had not started),
    /// `owned` when it withdrew the queued submission or the held input,
    /// or aborted the run that placed it, `ran` when the prompt already ran
    /// (or runs) as a command or a settled submission, and `notWithdrawn`
    /// when the prompt left where the cancel could reach it (a held input
    /// a release delivered or a clear dropped).
    pub(crate) async fn handle_cancel_prompt_admission(&self, payload: &Value) -> CommandResult {
        let hosted = self.ready_session()?;
        let admission_id = payload
            .get("admissionId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let scope = match payload.get("cancelOwned").and_then(Value::as_bool) {
            Some(true) => CancelScope::Owned,
            Some(false) | None => CancelScope::Waiting,
        };
        let found = self.prompt_admissions.cancel(admission_id, scope).await;
        let status = self.withdraw_owned(&hosted, found).await?;
        Ok(Some(json!({ "status": status })))
    }

    /// Only started submissions and held inputs require durable withdrawal.
    async fn withdraw_owned(
        &self,
        hosted: &crate::worker::HostedSession,
        found: Cancellation,
    ) -> anyhow::Result<&'static str> {
        let (admission_id, status) = match found {
            Cancellation::Unknown => return Ok("unknown"),
            Cancellation::Cancelled => return Ok("cancelled"),
            Cancellation::Owned => return Ok("owned"),
            Cancellation::Ran => return Ok("ran"),
            Cancellation::Held(admission_id) => {
                let removed = crate::worker::mutate_withdrawn(
                    hosted,
                    &self.core,
                    &self.events,
                    |mut state| {
                        // The store gate may have let a newer hold through first.
                        let removed = self
                            .prompt_admissions
                            .current(&admission_id, |_| {
                                let before = state.held.len();
                                state.held.retain(|input| {
                                    input.request.as_deref() != Some(admission_id.as_ref())
                                });
                                state.held.len() != before
                            })
                            .unwrap_or(false);
                        (state, removed)
                    },
                )
                .await?;
                (admission_id, if removed { "owned" } else { "notWithdrawn" })
            }
            Cancellation::Admitted(admission_id, submission) => {
                let cx = &eukhe_chord::context::BACKGROUND_CONTEXT;
                let main = hosted.main()?;
                let aborted = hosted
                    .harness()
                    .abort_submission(submission, Some(main.id()), cx)
                    .await?;
                let status = match aborted {
                    eukhe_durable::harness::AbortSubmissionResult::AlreadyPlaced => {
                        main.abort(
                            eukhe_durable::harness::types::ConversationAbortOptions::default(),
                            cx,
                        )
                        .await?;
                        return Ok("owned");
                    }
                    eukhe_durable::harness::AbortSubmissionResult::Aborted => "owned",
                    eukhe_durable::harness::AbortSubmissionResult::Settled => "ran",
                    eukhe_durable::harness::AbortSubmissionResult::NotFound => "notWithdrawn",
                };
                (admission_id, status)
            }
        };
        self.prompt_admissions.current(&admission_id, |slot| {
            slot.remove();
        });
        Ok(status)
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;

    use super::*;

    #[test]
    fn late_cancellation_cannot_cancel_a_reused_public_id() {
        let previous = uuid::Uuid::from_u128(1);
        let current = uuid::Uuid::from_u128(2);
        let mut state = PromptAdmission::Routed {
            worker_id: "worker".to_owned(),
            token: current,
        };
        state.record_cancel(previous, Some("cancelled"));
        assert!(
            matches!(state.cancel(), PromptAdmission::Routed { token, .. } if token == current)
        );
        state.record_cancel(current, Some("owned"));
        assert!(matches!(state.cancel(), PromptAdmission::Owned));
    }

    #[test]
    fn rekey_moves_a_live_admission_under_the_new_session_id() {
        let table = PromptAdmissionTable::default();
        table
            .register("stale-id", "adm-1")
            .expect("register admission");
        let old_key = prompt_admission_key("stale-id", "adm-1");
        let new_key = prompt_admission_key("current-id", "adm-1");
        assert!(table.rekey(&old_key, &new_key));
        assert!(table.with(&old_key, |_| ()).is_none());
        assert!(table.with(&new_key, |_| ()).is_some());
        // A settled (already-removed) admission stays absent.
        table.remove(&new_key);
        assert!(!table.rekey(&new_key, &old_key));
        assert!(table.with(&old_key, |_| ()).is_none());
    }

    #[test]
    fn rekey_never_overwrites_an_occupied_destination() {
        let table = PromptAdmissionTable::default();
        table.register("stale-id", "adm-1").expect("register");
        table.register("current-id", "adm-1").expect("register");
        let from = prompt_admission_key("stale-id", "adm-1");
        let to = prompt_admission_key("current-id", "adm-1");
        // The refusal is reported: the caller keeps addressing the
        // admission under `from` (the route's cancel/remove stay keyed
        // there instead of hitting the concurrent prompt's record).
        assert!(!table.rekey(&from, &to));
        assert!(table.with(&from, |_| ()).is_some());
        assert!(table.with(&to, |_| ()).is_some());
    }

    #[test]
    fn sole_admission_id_match_resolves_but_ambiguity_stays_unknown() {
        let table = PromptAdmissionTable::default();
        table.register("sess-a", "adm-1").expect("register");
        assert_eq!(
            table.cancel_sole("adm-1").map(|(key, _)| key),
            Some(prompt_admission_key("sess-a", "adm-1"))
        );
        // The same admission id under a second session is ambiguous: no
        // last-resort match.
        table.register("sess-b", "adm-1").expect("register");
        assert!(table.cancel_sole("adm-1").is_none());
        assert!(table.cancel_sole("").is_none());
    }

    #[test]
    fn a_nul_in_either_key_half_is_refused_at_registration() {
        let table = PromptAdmissionTable::default();
        // A NUL in the admission id forges the stale-id cancel's
        // NUL-prefixed suffix match ("prefix<NUL>target" ends with
        // "<NUL>target").
        assert_eq!(
            table
                .register("sess-a", "prefix\0target")
                .map_err(|error| error.to_string()),
            Err("admissionId must not contain NUL".to_string())
        );
        // A NUL in the session id forges a different half-split of the
        // same exact key (session "s<NUL>t" + admission "u" builds the
        // key that session "s" + admission "t<NUL>u" addresses).
        assert_eq!(
            table
                .register("s\0t", "u")
                .map_err(|error| error.to_string()),
            Err("activeSessionId must not contain NUL".to_string())
        );
        // Both refusals left nothing registered, so neither forged key
        // exists under any half-split.
        assert!(table.cancel_sole("target").is_none());
        assert!(table.cancel_sole("t\0u").is_none());
    }

    /// A `cancelOwned` cancel answers what the admission became: one that
    /// has not started (its prompt waits at the run gate) is withdrawn at
    /// once and never starts; a starting one is waited for until it is
    /// queued, held or gone; a running command answers itself and clears
    /// when it ends. A plain cancel before the commit refuses the prompt.
    #[tokio::test]
    async fn a_cancel_owned_answers_what_the_admission_became() {
        let admissions = WorkerAdmissions::new();
        let mut at_gate = admissions
            .register("at-gate")
            .commit()
            .expect("a waiting admission commits");
        assert_eq!(
            admissions.cancel("at-gate", CancelScope::Owned).await,
            Cancellation::Cancelled
        );
        assert_eq!(at_gate.start(), Err(AdmissionCancelled));

        let starting = |admission_id: &str| {
            let mut committed = admissions
                .register(admission_id)
                .commit()
                .expect("a waiting admission commits");
            assert_eq!(committed.start(), Ok(()));
            committed
        };
        let failed = starting("failed");
        let cancel = admissions.cancel("failed", CancelScope::Owned);
        tokio::pin!(cancel);
        assert!(futures::poll!(&mut cancel).is_pending());
        drop(failed);
        assert_eq!(cancel.await, Cancellation::Unknown);

        let submission = eukhe_durable::types::SubmissionId::from_number(7);
        let queued = starting("queued");
        let cancel = admissions.cancel("queued", CancelScope::Owned);
        tokio::pin!(cancel);
        assert!(futures::poll!(&mut cancel).is_pending());
        let queued = queued.admitted(submission);
        assert_eq!(
            cancel.await,
            Cancellation::Admitted(Arc::from("queued"), submission)
        );
        drop(queued);

        let held = starting("held");
        let cancel = admissions.cancel("held", CancelScope::Owned);
        tokio::pin!(cancel);
        assert!(futures::poll!(&mut cancel).is_pending());
        held.held();
        assert_eq!(cancel.await, Cancellation::Held(Arc::from("held")));

        let mut command = admissions
            .register("command")
            .commit()
            .expect("a waiting admission commits");
        assert_eq!(command.command(), Ok(()));
        assert_eq!(
            admissions.cancel("command", CancelScope::Owned).await,
            Cancellation::Ran
        );
        drop(command);
        assert_eq!(
            admissions.cancel("command", CancelScope::Owned).await,
            Cancellation::Unknown
        );

        let early = admissions.register("early");
        assert_eq!(
            admissions.cancel("early", CancelScope::Waiting).await,
            Cancellation::Cancelled
        );
        assert_eq!(early.commit().err(), Some(AdmissionCancelled));
    }

    #[tokio::test]
    async fn replacement_does_not_inherit_the_first_prompts_cancel_or_cleanup(
    ) -> Result<(), AdmissionCancelled> {
        let admissions = WorkerAdmissions::new();
        let mut first = admissions.register("retry").commit()?;
        first.start()?;
        let cancel = admissions.cancel("retry", CancelScope::Owned);
        tokio::pin!(cancel);
        assert!(futures::poll!(&mut cancel).is_pending());
        let mut next = admissions.register("retry").commit()?;
        assert_eq!(cancel.await, Cancellation::Unknown);
        drop(first.admitted(eukhe_durable::types::SubmissionId::from_number(1)));
        assert_eq!(next.command(), Ok(()));
        assert_eq!(
            admissions.cancel("retry", CancelScope::Owned).await,
            Cancellation::Ran
        );
        Ok(())
    }

    async fn cancel_owned(worker: &Worker, admission_id: &str) -> Option<Value> {
        worker
            .dispatch(
                "cancel_prompt_admission",
                &json!({ "admissionId": admission_id, "cancelOwned": true }),
            )
            .await
            .data
    }

    fn status(status: &str) -> Option<Value> {
        Some(json!({ "status": status }))
    }

    /// Drive `prompt` until its admission commits (it may wait on the
    /// session's own writes first).
    async fn until_committed<F: Future>(
        worker: &Worker,
        mut prompt: std::pin::Pin<&mut F>,
        admission_id: &str,
    ) {
        while worker.prompt_admissions.lock().get(admission_id) != Some(&WorkerAdmission::Committed)
        {
            assert!(futures::poll!(prompt.as_mut()).is_pending());
            tokio::task::yield_now().await;
        }
    }

    /// A `cancelOwned` cancel that arrives while a restart decision holds
    /// the run gate closed answers at once, and the prompts waiting at the
    /// gate (a typed prompt and a `/compact`) never run: the cancels finish
    /// before the gate opens.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_cancel_owned_behind_a_closed_run_gate_answers_at_once() {
        let (_dir, worker) = crate::durable_test_support::created_worker_with(
            "cancel-gate",
            json!(["ran"]),
            json!({ "noSession": true }),
        )
        .await;
        assert!(worker.dispatch("worker_quiesce", &json!({})).await.success);
        let typed_payload = json!({ "message": "withdraw me", "admissionId": "adm-typed" });
        let typed = worker.dispatch("prompt_and_wait", &typed_payload);
        tokio::pin!(typed);
        let compact_payload = json!({ "message": "/compact", "admissionId": "adm-compact" });
        let compact = worker.dispatch("prompt_and_wait", &compact_payload);
        tokio::pin!(compact);
        // Each prompt commits its admission, then waits at the closed gate.
        until_committed(&worker, typed.as_mut(), "adm-typed").await;
        until_committed(&worker, compact.as_mut(), "adm-compact").await;

        assert_eq!(
            cancel_owned(&worker, "adm-typed").await,
            status("cancelled")
        );
        assert_eq!(
            cancel_owned(&worker, "adm-compact").await,
            status("cancelled")
        );
        assert!(worker.dispatch("worker_release", &json!({})).await.success);
        for answered in [typed.await, compact.await] {
            assert_eq!(
                answered.error.as_deref(),
                Some("Prompt admission was cancelled."),
                "{answered:?}"
            );
        }
        let answers = crate::durable_test_support::worker_rows(&worker, "pi.assistant").await;
        assert!(answers.is_empty(), "a cancelled prompt ran: {answers:?}");
    }

    /// A `cancelOwned` cancel of a prompt an input-pause lease parked
    /// withdraws it from the held inputs, and answers `notWithdrawn` for
    /// one a queue clear already dropped: never `owned` with nothing
    /// withdrawn. Neither runs once the lease is released.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_cancel_owned_withdraws_a_held_prompt() {
        let (_dir, worker) = crate::durable_test_support::created_worker_with(
            "cancel-held",
            json!(["next answer"]),
            json!({ "noSession": true }),
        )
        .await;
        let pause = worker
            .dispatch(
                "acquire_session_input_pause",
                &json!({ "leaseKey": "stop", "clientId": "acp" }),
            )
            .await;
        let pause_id = pause.data.expect("a pause id")["pauseId"].clone();
        for admission_id in ["adm-held", "adm-cleared"] {
            let parked = worker
                .dispatch(
                    "prompt",
                    &json!({ "message": admission_id, "admissionId": admission_id }),
                )
                .await;
            assert!(parked.success, "{parked:?}");
        }
        let held = || -> Vec<String> {
            crate::worker::lock_core(&worker.core)
                .held
                .iter()
                .map(|input| input.text.clone())
                .collect()
        };
        assert_eq!(held(), ["adm-held", "adm-cleared"]);

        assert_eq!(cancel_owned(&worker, "adm-held").await, status("owned"));
        assert_eq!(held(), ["adm-cleared"]);
        assert!(
            worker
                .dispatch("abort_and_clear_queue", &json!({}))
                .await
                .success
        );
        assert_eq!(
            cancel_owned(&worker, "adm-cleared").await,
            status("notWithdrawn")
        );

        let released = worker
            .dispatch(
                "release_session_input_pause",
                &json!({ "pauseId": pause_id, "clientId": "acp" }),
            )
            .await;
        assert!(released.success, "{released:?}");
        // Nothing withdrawn is delivered: the next prompt is the only one
        // the session placed.
        let next = worker
            .dispatch("prompt_and_wait", &json!({ "message": "next" }))
            .await;
        assert!(next.success, "{next:?}");
        let users = crate::durable_test_support::worker_rows(&worker, "pi.user").await;
        assert_eq!(users.len(), 1, "{users:?}");
        assert!(users[0].to_string().contains("next"), "{users:?}");
    }

    /// A prompt that runs as a typed session command or a `/budget` toggle
    /// answers `ran` to a `cancelOwned` cancel while it runs (there is
    /// nothing to withdraw), and its admission clears once it ends.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_cancel_owned_of_a_session_command_answers_that_it_ran() {
        let (_dir, worker) = crate::durable_test_support::created_worker_with(
            "cancel-command",
            json!([]),
            json!({ "noSession": true }),
        )
        .await;
        // The admission as a command prompt holds it while the command runs.
        let mut running = worker
            .prompt_admissions
            .register("adm-running")
            .commit()
            .expect("a waiting admission commits");
        assert_eq!(running.command(), Ok(()));
        assert_eq!(cancel_owned(&worker, "adm-running").await, status("ran"));
        drop(running);
        assert_eq!(
            cancel_owned(&worker, "adm-running").await,
            status("unknown")
        );

        for (message, admission_id) in [("/accept", "adm-accept"), ("/budget off", "adm-budget")] {
            let _ = worker
                .dispatch(
                    "prompt_and_wait",
                    &json!({ "message": message, "admissionId": admission_id }),
                )
                .await;
            assert_eq!(
                cancel_owned(&worker, admission_id).await,
                status("unknown"),
                "{message}"
            );
        }
    }
}
