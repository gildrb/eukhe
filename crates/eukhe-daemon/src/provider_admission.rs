use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use eukhe_core::admission::{
  AdmissionError, AdmissionLimits, AdmissionRegistry, AdmissionRejected, AdmissionRequest,
  ModelPermit, ProviderAdmission, ProviderPermit, QueuedNotice,
};
use eukhe_types::daemon::AdmissionPriority;
use eukhe_types::platform::file_stamp::{stamp, FileStamp};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::protocol::{response_failure, response_success, DaemonResponse};
use crate::supervisor::{Outbound, Supervisor};
use crate::supervisor_link::SupervisorLink;

pub(crate) const QUEUED_FRAME: &str = "provider_admission_queued";

pub(crate) const PREEMPTED_FRAME: &str = "provider_admission_preempted";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, PartialEq, Eq)]
enum LimitsSource {
  Unread,
  Read(Option<FileStamp>),
}

struct ConnectionSlots {
  closed: CancellationToken,
  permits: Vec<ProviderPermit>,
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
      eukhe_core::settings::SettingsManager::create(&self.agent_dir, &self.agent_dir)
        .get_admission_limits();
    self.registry.apply_limits(&limits);
  }

  fn open(&self, connection_id: &str, open: impl FnOnce() -> bool) -> Option<CancellationToken> {
    let mut connections = self
      .connections
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
    if let Some(slots) = connections.get(connection_id) {
      return Some(slots.closed.clone());
    }
    if !open() {
      return None;
    }
    let closed = CancellationToken::new();
    connections.insert(
      connection_id.to_owned(),
      ConnectionSlots {
        closed: closed.clone(),
        permits: Vec::new(),
      },
    );
    Some(closed)
  }

  fn keep(&self, connection_id: &str, permit: ProviderPermit) -> bool {
    let mut connections = self
      .connections
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
    let Some(slots) = connections.get_mut(connection_id) else {
      return false;
    };
    slots.permits.push(permit);
    true
  }

  pub(crate) fn close_connection(&self, connection_id: &str) {
    let removed = self
      .connections
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .remove(connection_id);
    if let Some(slots) = removed {
      slots.closed.cancel();
      drop(slots.permits);
    }
  }

  #[cfg(test)]
  pub(crate) fn snapshot(&self, provider_id: &str) -> eukhe_core::admission::AdmissionSnapshot {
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

impl Supervisor {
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
    let Some(closed) = admission.open(connection_id, || {
      self
        .client_connections
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains_key(connection_id)
    }) else {
      return failure("the admission connection closed");
    };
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
    if !admission.keep(connection_id, permit) {
      return failure("the admission connection closed");
    }
    match priority {
      AdmissionPriority::Interactive => {}
      AdmissionPriority::Background => {
        let frame = json!({
            "type": PREEMPTED_FRAME,
            "commandId": command_id,
            "providerId": provider_id,
        });
        let stream = stream.clone();
        tokio::spawn(async move {
          tokio::select! {
              () = preempted.cancelled() => {
                  let _ = stream.send((vec![Outbound::Line(frame)], false)).await;
              }
              () = closed.cancelled() => {}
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

struct Watching(tokio::task::JoinHandle<()>);

impl Drop for Watching {
  fn drop(&mut self) {
    self.0.abort();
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
    let (response, mut connection) = match held {
      Ok(held) => held,
      Err(error) => {
        return Err(AdmissionError::Unavailable {
          provider_id,
          reason: format!("{error:#}"),
        })
      }
    };
    if response.success {
      return Ok(match priority {
        AdmissionPriority::Interactive => ModelPermit::holding(connection),
        AdmissionPriority::Background => {
          let watched = preempted.clone();
          let watch = tokio::spawn(async move {
            if let Err(error) = connection.until_frame(PREEMPTED_FRAME).await {
              tracing::warn!("the background admission connection failed: {error:#}");
            }
            watched.cancel();
          });
          ModelPermit::preemptible(Watching(watch), preempted)
        }
      });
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
