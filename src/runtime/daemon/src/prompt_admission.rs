use std::collections::{
  hash_map::{Entry, OccupiedEntry},
  HashMap,
};
use std::sync::{Arc, Mutex};

use eukhe_core::session::submission::withdrawn::InputTurn;
use eukhe_core::session::submission::{PromptTicket, Withdrawal};
use eukhe_durable::types::SubmissionId;
use serde_json::{json, Value};

use crate::protocol::{local_reply, response_failure, response_success};
use crate::supervisor::{client_command_payload, client_route, Supervisor, ROUTE_TIMEOUT_MS};
use crate::transport::backpressure::RouteAdmission;
use crate::worker::{CommandResult, Worker, WorkerInputs};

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

fn prompt_admission_key(active_session_id: &str, admission_id: &str) -> String {
  format!("{active_session_id}\u{0}{admission_id}")
}

pub(crate) const ATTACHMENT_CHANGED: &str =
  "Session attachment changed; reconnect before sending a prompt";

const ACP_ADMISSION: &str = "prompt-admission:";
const WORKER_ADMISSION: &str = "supervisor-admission:";

pub(crate) fn new_acp_admission() -> String {
  format!("{ACP_ADMISSION}{}", uuid::Uuid::new_v4())
}

// Keep cancellation private and unique per route even when two clients use
// the same id. Only ACP's public correlation UUID may accompany that token.
fn worker_admission(token: uuid::Uuid, client_id: &str) -> String {
  if let Some(id) = client_id.strip_prefix(ACP_ADMISSION) {
    if let Ok(id) = id.parse::<uuid::Uuid>() {
      return format!("{WORKER_ADMISSION}{token}:{ACP_ADMISSION}{id}");
    }
  }
  format!("{WORKER_ADMISSION}{token}")
}

pub(crate) fn acp_admission(request: &str) -> Option<&str> {
  let (_, public) = request.strip_prefix(WORKER_ADMISSION)?.split_once(':')?;
  public.starts_with(ACP_ADMISSION).then_some(public)
}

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

pub(crate) struct PromptRoute {
  table: Arc<PromptAdmissionTable>,
  key: String,
  session_len: usize,
}

impl Drop for PromptRoute {
  fn drop(&mut self) {
    self.table.remove(&self.key);
  }
}

#[derive(Default)]
pub(crate) struct PromptAdmissionTable {
  admissions: Mutex<HashMap<String, PromptAdmission>>,
}

impl PromptAdmissionTable {
  pub(crate) fn register_prompt(
    self: &Arc<Self>,
    command: &eukhe_types::daemon::DaemonCommand,
  ) -> Result<Option<PromptRoute>, AdmissionRegisterError> {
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
      table: Arc::clone(self),
      key: self.register(active_session_id, admission_id)?,
      session_len: active_session_id.len(),
    }))
  }

  fn register(
    &self,
    active_session_id: &str,
    admission_id: &str,
  ) -> Result<String, AdmissionRegisterError> {
    if admission_id.is_empty() {
      return Err(AdmissionRegisterError::EmptyAdmissionId);
    }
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
    self
      .update(&key, PromptAdmission::cancel)
      .map(|state| (key, state))
  }

  fn cancel_sole(&self, admission_id: &str) -> Option<(String, PromptAdmission)> {
    let mut admissions = self
      .admissions
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut matches = admissions.iter_mut().filter(|(key, _)| {
      key
        .split_once('\0')
        .is_some_and(|(_, id)| id == admission_id)
    });
    let (key, state) = matches.next()?;
    matches
      .next()
      .is_none()
      .then(|| (key.clone(), state.cancel()))
  }

  fn remove(&self, key: &str) {
    self
      .admissions
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .remove(key);
  }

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
  pub(crate) async fn route_prompt_with_admission(
    self: &Arc<Self>,
    mut route: PromptRoute,
    command: &eukhe_types::daemon::DaemonCommand,
    client_id: &str,
    attached: &Arc<crate::supervisor::subscribers::ClientSubscriptions>,
    command_id: String,
    type_name: String,
  ) -> (Vec<Value>, bool) {
    let active_session_id = &route.key[..route.session_len];
    let table = &route.table;
    if table.with(&route.key, |state| {
      matches!(state, PromptAdmission::Cancelled)
    }) == Some(true)
    {
      return Self::admission_failure(&command_id, &type_name, "Prompt admission was cancelled.");
    }
    let (timeout, admission) = client_route(command);
    let mut rebound_to: Option<String> = None;
    let resident = if let Ok(resident) = self.resolve_session(active_session_id).await {
      resident
    } else if let Some(resident) = self.binding_target(active_session_id).await {
      use eukhe_types::daemon::DaemonCommand;
      if matches!(
        command,
        DaemonCommand::Prompt { rest, .. } | DaemonCommand::PromptAndWait { rest, .. }
          if rest.get("requirePinnedSession").and_then(Value::as_bool) == Some(true)
      ) {
        return Self::admission_failure(&command_id, &type_name, ATTACHMENT_CHANGED);
      }
      let admission_id = &route.key[route.session_len + 1..];
      let rekeyed = prompt_admission_key(&resident.worker_id, admission_id);
      if !table.rekey(&route.key, &rekeyed) {
        let error = AdmissionRegisterError::InUse {
          admission_id: admission_id.to_owned(),
        };
        return Self::admission_failure(&command_id, &type_name, &error.to_string());
      }
      let previous = std::mem::replace(&mut route.key, rekeyed);
      rebound_to = Some(
        self
          .rebind_connection(&previous[..route.session_len], &resident, attached)
          .await,
      );
      resident
    } else {
      let message = format!("Unknown active session: {active_session_id}");
      return Self::admission_failure(&command_id, &type_name, &message);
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
      return Self::admission_failure(&command_id, &type_name, "Prompt admission was cancelled.");
    }
    let (command_type, mut payload) = match client_command_payload(command, client_id) {
      Ok(payload) => payload,
      Err(error) => return Self::admission_failure(&command_id, &type_name, &error.to_string()),
    };
    let admission_id = payload["admissionId"].as_str().unwrap_or_default();
    payload["admissionId"] = Value::String(worker_admission(token, admission_id));
    if let Some(current) = &rebound_to {
      payload["activeSessionId"] = json!(current);
    }
    let routed =
      self.route_command_ready_typed(&resident, command_type, payload, timeout, admission);
    let Some(response) = attached.unless_requester_gone(routed, admission).await else {
      return (Vec::new(), false);
    };
    let mut response = match response {
      Ok(response) => response,
      Err(error) => return Self::admission_failure(&command_id, &type_name, &error.to_string()),
    };
    drop(route);
    response.id = Some(command_id);
    local_reply(&response)
  }

  pub(crate) async fn handle_cancel_prompt_admission(
    self: &Arc<Self>,
    table: &PromptAdmissionTable,
    active_session_id: &str,
    admission_id: &str,
    cancel_owned: Option<bool>,
    command_id: &str,
    type_name: &str,
  ) -> (Vec<Value>, bool) {
    let target = if let Some(target) =
      table.cancel(prompt_admission_key(active_session_id, admission_id))
    {
      Some(target)
    } else {
      self
        .binding_target(active_session_id)
        .await
        .and_then(|resident| table.cancel(prompt_admission_key(&resident.worker_id, admission_id)))
        .or_else(|| table.cancel_sole(admission_id))
    };
    match target {
      None => Self::admission_status(command_id, type_name, "unknown"),
      Some((_, PromptAdmission::Waiting | PromptAdmission::Cancelled)) => {
        Self::admission_status(command_id, type_name, "cancelled")
      }
      Some((_, PromptAdmission::Owned)) => Self::admission_status(command_id, type_name, "owned"),
      Some((key, PromptAdmission::Routed { worker_id, token })) => {
        let Some(resident) = self.registry.get(&worker_id).await else {
          return Self::admission_status(command_id, type_name, "cancelled");
        };
        let mut payload = json!({
            "activeSessionId": worker_id,
            "admissionId": worker_admission(token, admission_id),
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
          Err(error) => return Self::admission_failure(command_id, type_name, &error.to_string()),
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

#[derive(Clone, Debug, PartialEq, Eq)]
enum WorkerAdmission {
  Waiting,
  Committed,
  Starting,
  Admitted(PromptTicket),
  Held(Arc<str>),
  Command,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CancelScope {
  Waiting,
  Owned,
}

#[derive(Debug, PartialEq, Eq)]
enum Cancellation {
  Unknown,
  Cancelled,
  Owned,
  Ran,
  Admitted(Arc<str>, PromptTicket),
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

  pub(crate) fn has_other_than(&self, id: SubmissionId) -> bool {
    self.lock().values().any(|admission| {
      !matches!(admission, WorkerAdmission::Admitted(ticket) if ticket.submission() == id)
    })
  }

  fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Arc<str>, WorkerAdmission>> {
    self
      .0
      .admissions
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
  }

  pub(crate) fn register(&self, admission_id: &str) -> PendingAdmission {
    let id = Arc::<str>::from(admission_id);
    let mut admissions = self.lock();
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
      submission: None,
    }
  }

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

  pub(crate) fn parked(&self, submission: SubmissionId, request: &str) {
    let mut admissions = self.lock();
    for state in admissions.values_mut() {
      if matches!(state, WorkerAdmission::Admitted(ticket) if ticket.submission() == submission) {
        *state = WorkerAdmission::Held(Arc::from(request));
        break;
      }
    }
  }

  pub(crate) fn replayed(&self, request: &str, ticket: PromptTicket) -> Option<PendingAdmission> {
    let mut admissions = self.lock();
    let (id, state) = admissions.iter_mut().find(
      |(_, state)| matches!(state, WorkerAdmission::Held(parked) if parked.as_ref() == request),
    )?;
    let submission = ticket.submission();
    *state = WorkerAdmission::Admitted(ticket);
    Some(PendingAdmission {
      admissions: self.clone(),
      id: Arc::clone(id),
      submission: Some(submission),
    })
  }

  async fn cancel(&self, id: &str, scope: CancelScope) -> Cancellation {
    let mut starting = None;
    loop {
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
            | WorkerAdmission::Held(_)
            | WorkerAdmission::Admitted(_),
            CancelScope::Waiting,
          ) => return Cancellation::Owned,
          (WorkerAdmission::Command, CancelScope::Owned) => return Cancellation::Ran,
          (WorkerAdmission::Held(_), CancelScope::Owned) => {
            return Cancellation::Held(Arc::clone(key))
          }
          (WorkerAdmission::Admitted(submission), CancelScope::Owned) => {
            return Cancellation::Admitted(Arc::clone(key), submission.clone());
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

pub(crate) struct PendingAdmission {
  admissions: WorkerAdmissions,
  id: Arc<str>,
  submission: Option<SubmissionId>,
}

impl PendingAdmission {
  pub(crate) fn commit(self) -> Result<CommittedAdmission, AdmissionCancelled> {
    self.advance(&WorkerAdmission::Waiting, WorkerAdmission::Committed)?;
    Ok(CommittedAdmission(self))
  }

  fn advance(
    &self,
    from: &WorkerAdmission,
    next: WorkerAdmission,
  ) -> Result<(), AdmissionCancelled> {
    let changed = self.admissions.current(&self.id, |mut slot| {
      let state = slot.get_mut();
      if state != from {
        return Err(AdmissionCancelled);
      }
      *state = next;
      Ok(())
    });
    changed.unwrap_or(Err(AdmissionCancelled))
  }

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
      if matches!(slot.get(), WorkerAdmission::Held(_))
        || matches!(slot.get(), WorkerAdmission::Admitted(ticket) if self.submission != Some(ticket.submission()))
      {
        return false;
      }
      slot.remove() == WorkerAdmission::Starting
    });
    if removed == Some(true) {
      self.admissions.0.changed.notify_waiters();
    }
  }
}

pub(crate) struct CommittedAdmission(PendingAdmission);

impl CommittedAdmission {
  pub(crate) fn start(self) -> Result<StartingAdmission, AdmissionCancelled> {
    self
      .0
      .advance(&WorkerAdmission::Committed, WorkerAdmission::Starting)?;
    Ok(StartingAdmission(self.0))
  }

  pub(crate) fn command(&mut self) -> Result<(), AdmissionCancelled> {
    self
      .0
      .advance(&WorkerAdmission::Committed, WorkerAdmission::Command)
  }
}

pub(crate) struct StartingAdmission(PendingAdmission);

impl StartingAdmission {
  pub(crate) fn admitted(mut self, submission: PromptTicket) -> Self {
    self.0.submission = Some(submission.submission());
    self.0.placed(WorkerAdmission::Admitted(submission));
    self
  }

  pub(crate) fn held(self) {
    self.0.placed(WorkerAdmission::Held(Arc::clone(&self.0.id)));
  }
}

impl Worker {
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

  async fn withdraw_owned(
    &self,
    hosted: &crate::worker::HostedSession,
    found: Cancellation,
  ) -> anyhow::Result<&'static str> {
    let admission_id = match found {
      Cancellation::Unknown => return Ok("unknown"),
      Cancellation::Cancelled => return Ok("cancelled"),
      Cancellation::Owned => return Ok("owned"),
      Cancellation::Ran => return Ok("ran"),
      Cancellation::Held(id) | Cancellation::Admitted(id, _) => id,
    };
    let inputs = WorkerInputs::new(hosted, &self.core, &self.events)?;
    let turn = InputTurn::enter(&inputs).await;
    let current = self
      .prompt_admissions
      .current(&admission_id, |slot| slot.get().clone());
    let status = match current {
      Some(WorkerAdmission::Held(request)) => {
        if turn.cancel(&request).await? {
          "owned"
        } else {
          "notWithdrawn"
        }
      }
      Some(WorkerAdmission::Admitted(ticket)) => {
        let withdrawal = ticket.withdraw(&eukhe_chord::context::BACKGROUND_CONTEXT);
        drop(turn);
        match withdrawal.await? {
          Withdrawal::Aborted => "owned",
          Withdrawal::Settled => "ran",
          Withdrawal::NotFound => "notWithdrawn",
        }
      }
      Some(
        WorkerAdmission::Command
        | WorkerAdmission::Waiting
        | WorkerAdmission::Committed
        | WorkerAdmission::Starting,
      )
      | None => return Ok("unknown"),
    };
    self.prompt_admissions.current(&admission_id, |slot| {
      slot.remove();
    });
    Ok(status)
  }
}

#[cfg(test)]
mod tests;
