use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use eukhe_core::session::admission::{
  AdmissionError, AdmissionFeedback, AdmissionLimits, AdmissionOutcome, AdmissionRegistry,
  AdmissionRejected, AdmissionRequest, ModelPermit, ProviderAdmission, ProviderPermit,
  QueuedNotice,
};
use eukhe_platform::file_stamp::{stamp, FileStamp};
use eukhe_types::daemon::AdmissionPriority;
use serde_json::{json, Value};
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::protocol::{response_failure, response_success, DaemonResponse};
use crate::supervisor::{Outbound, Supervisor};
use crate::supervisor_link::{HeldLink, SupervisorLink};

pub(crate) const QUEUED_FRAME: &str = "provider_admission_queued";

pub(crate) const PREEMPTED_FRAME: &str = "provider_admission_preempted";

const FINISH: &str = "provider_admission_finish";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, PartialEq, Eq)]
enum LimitsSource {
  Unread,
  Read(Option<FileStamp>),
}

enum Grant {
  Waiting,
  Held(ProviderPermit),
}

struct Slot {
  _close: DropGuard,
  grant: Grant,
}

type ConnectionSlots = HashMap<String, Slot>;

struct Pending<'a> {
  admission: &'a SupervisorAdmission,
  connection_id: &'a str,
  acquire_id: &'a str,
  closed: CancellationToken,
}

impl Drop for Pending<'_> {
  fn drop(&mut self) {
    self
      .admission
      .take_if(self.connection_id, self.acquire_id, |grant| {
        !self.closed.is_cancelled() && matches!(grant, Grant::Waiting)
      });
  }
}

impl Pending<'_> {
  fn keep(self, permit: ProviderPermit) -> Option<CancellationToken> {
    let mut connections = self
      .admission
      .connections
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
    let slot = connections
      .get_mut(self.connection_id)?
      .get_mut(self.acquire_id)?;
    if self.closed.is_cancelled() {
      return None;
    }
    slot.grant = Grant::Held(permit);
    Some(self.closed.clone())
  }
}

pub(crate) struct SupervisorAdmission {
  agent_dir: PathBuf,
  registry: AdmissionRegistry,
  loaded: Mutex<LimitsSource>,
  connections: Mutex<HashMap<String, ConnectionSlots>>,
}

impl SupervisorAdmission {
  pub(crate) fn new(agent_dir: PathBuf) -> Self {
    Self {
      agent_dir,
      registry: AdmissionRegistry::default(),
      loaded: Mutex::new(LimitsSource::Unread),
      connections: Mutex::new(HashMap::new()),
    }
  }

  fn refresh_limits(&self) {
    let path = self.agent_dir.join("settings.json");
    let current = stamp(&path);
    {
      let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
      if *loaded == LimitsSource::Read(current) {
        return;
      }
      *loaded = LimitsSource::Read(current);
    }
    let limits: AdmissionLimits =
      eukhe_core::resources::settings::SettingsManager::create(&self.agent_dir, &self.agent_dir)
        .get_admission_limits();
    self.registry.apply_limits(&limits);
  }

  fn open<'a>(
    &'a self,
    connection_id: &'a str,
    acquire_id: &'a str,
    open: impl FnOnce() -> bool,
  ) -> Result<Pending<'a>, &'static str> {
    let mut connections = self
      .connections
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
    if !open() {
      return Err("the admission connection closed");
    }
    let slots = connections.entry(connection_id.to_owned()).or_default();
    let std::collections::hash_map::Entry::Vacant(slot) = slots.entry(acquire_id.to_owned()) else {
      return Err("duplicate admission acquire id");
    };
    let closed = CancellationToken::new();
    slot.insert(Slot {
      _close: closed.clone().drop_guard(),
      grant: Grant::Waiting,
    });
    Ok(Pending {
      admission: self,
      connection_id,
      acquire_id,
      closed,
    })
  }

  fn take_if(
    &self,
    connection_id: &str,
    acquire_id: &str,
    accept: impl FnOnce(&Grant) -> bool,
  ) -> Option<Grant> {
    let mut connections = self
      .connections
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
    let slots = connections.get_mut(connection_id)?;
    if !accept(&slots.get(acquire_id)?.grant) {
      return None;
    }
    let grant = slots.remove(acquire_id)?.grant;
    if slots.is_empty() {
      connections.remove(connection_id);
    }
    Some(grant)
  }

  pub(crate) fn close_connection(&self, connection_id: &str) {
    let removed = self
      .connections
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .remove(connection_id);
    drop(removed);
  }

  #[cfg(test)]
  pub(crate) fn snapshot(
    &self,
    provider_id: &str,
  ) -> eukhe_core::session::admission::AdmissionSnapshot {
    self.registry.controller(provider_id).snapshot()
  }
}

impl ProviderAdmission for SupervisorAdmission {
  #[tracing::instrument(level = "debug", skip_all, fields(provider = %request.provider_id))]
  async fn acquire(&self, request: AdmissionRequest) -> Result<ModelPermit, AdmissionError> {
    self.refresh_limits();
    self.registry.acquire(request).await
  }
}

pub(crate) struct AcquireCommand<'a> {
  pub(crate) command_id: &'a str,
  pub(crate) type_name: &'a str,
  pub(crate) worker_token: &'a str,
  pub(crate) provider_id: &'a str,
  pub(crate) priority: AdmissionPriority,
  pub(crate) connection_id: &'a str,
}

impl SupervisorAdmission {
  #[must_use]
  pub(crate) fn handle_provider_admission_finish(
    &self,
    command_id: &str,
    connection_id: &str,
    acquire_id: &str,
    outcome: &str,
    retry_after_ms: Option<u64>,
  ) -> DaemonResponse {
    let wire = serde::de::value::StrDeserializer::<serde::de::value::Error>::new(outcome);
    let Ok(outcome) = serde::Deserialize::deserialize(wire) else {
      return response_failure(Some(command_id), FINISH, "invalid admission outcome", None);
    };
    let Some(Grant::Held(permit)) = self.take_if(
      connection_id,
      acquire_id,
      |grant| matches!(grant, Grant::Held(permit) if !permit.preemption().is_cancelled()),
    ) else {
      return response_failure(
        Some(command_id),
        FINISH,
        "no matching admission permit",
        None,
      );
    };
    permit.finish_feedback(AdmissionFeedback {
      outcome,
      retry_after_ms,
    });
    response_success(Some(command_id), FINISH, None)
  }
}

impl Supervisor {
  #[must_use]
  pub fn handle_provider_admission_finish(
    &self,
    command_id: &str,
    connection_id: &str,
    acquire_id: &str,
    outcome: &str,
    retry_after_ms: Option<u64>,
  ) -> DaemonResponse {
    self.provider_admission.handle_provider_admission_finish(
      command_id,
      connection_id,
      acquire_id,
      outcome,
      retry_after_ms,
    )
  }

  pub(crate) async fn handle_provider_admission_acquire(
    self: &Arc<Self>,
    acquire: AcquireCommand<'_>,
    stream: &tokio::sync::mpsc::Sender<(Vec<Outbound>, bool)>,
  ) -> DaemonResponse {
    let AcquireCommand {
      command_id,
      type_name,
      worker_token,
      provider_id,
      priority,
      connection_id,
    } = acquire;
    let failure = |error: &str| response_failure(Some(command_id), type_name, error, None);
    if self.registry.find_by_token(worker_token).await.is_none() {
      return failure("Worker authentication failed");
    }
    let admission = &self.provider_admission;
    admission.refresh_limits();
    let pending = match admission.open(connection_id, command_id, || {
      self.registry.connection_open(connection_id)
    }) {
      Ok(pending) => pending,
      Err(error) => return failure(error),
    };
    let closed = &pending.closed;
    let controller = admission.registry.controller(provider_id);
    let (queued, queue_notice) = tokio::sync::oneshot::channel();
    let acquire = controller.acquire(
      priority,
      QueuedNotice::new(move || {
        let _ = queued.send(());
      }),
    );
    let notice = async {
      if queue_notice.await.is_ok() {
        let frame = json!({
          "type": QUEUED_FRAME,
          "commandId": command_id,
          "providerId": provider_id,
        });
        stream
          .send((vec![Outbound::Line(frame)], false))
          .await
          .map_err(|_| ())
      } else {
        Ok(())
      }
    };
    tokio::pin!(acquire, notice);
    let permit = tokio::select! {
      biased;
      () = closed.cancelled() => return failure("the admission connection closed"),
      sent = &mut notice => {
        if sent.is_err() {
          return failure("the admission reply connection closed");
        }
        tokio::select! {
          biased;
          () = closed.cancelled() => return failure("the admission connection closed"),
          permit = &mut acquire => permit,
        }
      }
      permit = &mut acquire => {
        tokio::select! {
          biased;
          () = closed.cancelled() => return failure("the admission connection closed"),
          sent = &mut notice => {
            if sent.is_err() {
              return failure("the admission reply connection closed");
            }
          }
        }
        permit
      }
    };
    let preempted = permit.preemption();
    let Some(closed) = pending.keep(permit) else {
      return failure("the admission connection closed");
    };
    match priority {
      AdmissionPriority::Interactive => {}
      AdmissionPriority::Background => {
        let frame = json!({
            "type": PREEMPTED_FRAME,
            "commandId": command_id,
            "providerId": provider_id,
        });
        let stream = stream.clone();
        let admission = Arc::clone(admission);
        let connection_id = connection_id.to_owned();
        let acquire_id = command_id.to_owned();
        tokio::spawn(async move {
          tokio::select! {
              biased;
              () = closed.cancelled() => {}
              () = preempted.cancelled() => {
                if admission.take_if(&connection_id, &acquire_id, |_| !closed.is_cancelled()).is_some() {
                  let _ = stream.send((vec![Outbound::Line(frame)], false)).await;
                }
              }
          }
        });
      }
    }
    response_success(
      Some(command_id),
      type_name,
      Some(json!({ "providerId": provider_id })),
    )
  }
}

pub(crate) struct LinkAdmission {
  link: SupervisorLink,
  worker_token: String,
}

impl LinkAdmission {
  pub(crate) fn new(supervisor_socket_path: PathBuf, worker_token: String) -> Self {
    Self {
      link: SupervisorLink::new(supervisor_socket_path),
      worker_token,
    }
  }
}

fn link_permit(
  priority: AdmissionPriority,
  preempted: CancellationToken,
  mut connection: HeldLink,
  acquire_id: String,
) -> ModelPermit {
  match priority {
    AdmissionPriority::Interactive => {
      let runtime = tokio::runtime::Handle::current();
      ModelPermit::reporting_feedback(preempted, move |feedback| {
        if feedback.outcome != AdmissionOutcome::Cancelled {
          runtime.spawn(report(connection, acquire_id, feedback));
        }
      })
    }
    AdmissionPriority::Background => {
      let (finish, feedback) = tokio::sync::oneshot::channel();
      let watched = preempted.clone();
      tokio::spawn(async move {
        tokio::select! {
          biased;
          result = connection.until_frame(PREEMPTED_FRAME) => {
            if let Err(error) = result {
              tracing::warn!("the background admission connection failed: {error:#}");
            }
            watched.cancel();
          }
          result = feedback => {
            if let Ok(feedback) = result {
              report(connection, acquire_id, feedback).await;
            }
          }
        }
      });
      ModelPermit::reporting_feedback(preempted, move |feedback| {
        if feedback.outcome != AdmissionOutcome::Cancelled {
          let _ = finish.send(feedback);
        }
      })
    }
  }
}

async fn report(mut connection: HeldLink, acquire_id: String, feedback: AdmissionFeedback) {
  let send = async {
    let mut command = json!({
      "type": FINISH,
      "acquireId": acquire_id,
      "outcome": feedback.outcome,
    });
    if let Some(ms) = feedback.retry_after_ms {
      command["retryAfterMs"] = ms.into();
    }
    connection.send(command).await?;
    while let Some(frame) = connection.next_frame().await? {
      if frame.get("type").and_then(Value::as_str) == Some("response") {
        let response: DaemonResponse = serde_json::from_value(frame)?;
        if response.success && response.command == FINISH {
          return anyhow::Ok(());
        }
        anyhow::bail!("admission feedback was refused");
      }
    }
    anyhow::bail!("admission connection closed before acknowledgement")
  };
  match tokio::time::timeout(CONNECT_TIMEOUT, send).await {
    Ok(Ok(())) => {}
    Ok(Err(error)) => tracing::warn!("admission feedback failed: {error:#}"),
    Err(_) => tracing::warn!("admission feedback timed out"),
  }
}

impl ProviderAdmission for LinkAdmission {
  #[tracing::instrument(
        level = "debug",
        skip_all,
        fields(provider = %request.provider_id, priority = ?request.priority)
    )]
  async fn acquire(&self, request: AdmissionRequest) -> Result<ModelPermit, AdmissionError> {
    let AdmissionRequest {
      provider_id,
      priority,
      on_queued,
    } = request;
    let mut on_queued = Some(on_queued);
    let preempted = CancellationToken::new();
    let preempted_early = preempted.clone();
    let command = json!({
        "type": "provider_admission_acquire",
        "workerToken": self.worker_token,
        "providerId": provider_id,
        "priority": priority,
    });
    let held = self
      .link
      .hold(command, CONNECT_TIMEOUT, |frame| {
        let kind = frame.get("type").and_then(Value::as_str);
        if kind == Some(QUEUED_FRAME) {
          if let Some(notice) = on_queued.take() {
            notice.notify();
          }
        } else if kind == Some(PREEMPTED_FRAME) {
          preempted_early.cancel();
        }
      })
      .await;
    let (response, connection) = match held {
      Ok(held) => held,
      Err(error) => {
        return Err(AdmissionError::Unavailable {
          provider_id,
          reason: format!("{error:#}"),
        })
      }
    };
    if response.success {
      let Some(acquire_id) = response.id else {
        return Err(AdmissionError::Unavailable {
          provider_id,
          reason: "missing admission command id".to_owned(),
        });
      };
      return Ok(link_permit(priority, preempted, connection, acquire_id));
    }
    let queue_limit = response
      .data
      .as_ref()
      .and_then(|data| data.get("queueLimit"))
      .and_then(Value::as_u64);
    if let Some(queue_limit) = queue_limit {
      Err(AdmissionError::QueueFull(AdmissionRejected {
        provider_id,
        queue_limit: u32::try_from(queue_limit).unwrap_or(u32::MAX),
      }))
    } else {
      Err(AdmissionError::Unavailable {
        provider_id,
        reason: response
          .error
          .unwrap_or_else(|| "request failed".to_owned()),
      })
    }
  }
}

#[cfg(test)]
mod tests;
