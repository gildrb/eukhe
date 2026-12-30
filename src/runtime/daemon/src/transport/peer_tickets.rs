use std::sync::atomic::Ordering;
use std::sync::Arc;

use anyhow::{anyhow, Result};
use eukhe_types::daemon::{
  AgentMessageAudience, DaemonPeerTransportTicket, DaemonWorkerCommand, DaemonWorkerLifecycle,
  DaemonWorkerPeerGrant,
};

use crate::protocol::{response_failure, response_success, DaemonResponse};
use crate::supervisor::registry::ResidentWorker;
use crate::supervisor::Supervisor;
use crate::transport::backpressure::RouteAdmission;
use crate::util;
use serde_json::Map;

pub(crate) const PEER_TRANSPORT_GRANT_TTL_MS: u64 = 10_000;
const GRANT_REGISTRATION_TIMEOUT_MS: u64 = 3_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PeerGrantPurpose {
  SessionClient,
  Worker,
}

impl PeerGrantPurpose {
  pub(crate) fn as_str(self) -> &'static str {
    match self {
      PeerGrantPurpose::SessionClient => "session_client",
      PeerGrantPurpose::Worker => "worker",
    }
  }
}

impl Supervisor {
  pub(crate) async fn handle_get_direct_worker_transport(
    self: &std::sync::Arc<Self>,
    command_id: &str,
    type_name: &str,
    selector: &str,
  ) -> DaemonResponse {
    ticket_response(
      command_id,
      type_name,
      self.issue_direct_transport(selector).await,
    )
  }

  pub(crate) async fn handle_get_worker_peer_transport(
    self: &std::sync::Arc<Self>,
    command_id: &str,
    type_name: &str,
    worker_token: &str,
    target_active_session_id: &str,
    audience: Option<AgentMessageAudience>,
  ) -> DaemonResponse {
    ticket_response(
      command_id,
      type_name,
      self
        .issue_worker_peer_transport(
          worker_token,
          target_active_session_id,
          audience.unwrap_or(AgentMessageAudience::Family),
        )
        .await,
    )
  }

  async fn issue_direct_transport(
    self: &std::sync::Arc<Self>,
    selector: &str,
  ) -> Result<DaemonPeerTransportTicket> {
    let resident = self.resolve_session(selector).await?;
    self
      .mint_peer_transport_ticket(&resident, PeerGrantPurpose::SessionClient)
      .await
  }

  async fn issue_worker_peer_transport(
    self: &std::sync::Arc<Self>,
    worker_token: &str,
    target_active_session_id: &str,
    audience: AgentMessageAudience,
  ) -> Result<DaemonPeerTransportTicket> {
    let Some(requester) = self.registry.find_by_token(worker_token).await else {
      return Err(::core::convert::Into::into(anyhow!(
        "Worker authentication failed"
      )));
    };
    let target = self.resolve_session(target_active_session_id).await?;
    if Arc::ptr_eq(&requester, &target) {
      return Err(anyhow!("Agent messaging cannot target the sending session"));
    }
    if audience == AgentMessageAudience::Family {
      self
        .admit_kin_resident(&requester, &target, target_active_session_id)
        .await
        .map_err(|refusal| anyhow!(refusal))?;
    }
    self
      .mint_peer_transport_ticket(&target, PeerGrantPurpose::Worker)
      .await
  }

  async fn mint_peer_transport_ticket(
    self: &std::sync::Arc<Self>,
    resident: &std::sync::Arc<ResidentWorker>,
    purpose: PeerGrantPurpose,
  ) -> Result<DaemonPeerTransportTicket> {
    if self.is_stopping(resident) {
      return Err(anyhow!("Supervisor is shutting down"));
    }
    if !resident.peer_transport_capable.load(Ordering::SeqCst) {
      return Err(anyhow!(
        "Session worker does not support direct peer transport"
      ));
    }
    self.require_available_worker_client(resident).await?;
    let (worker_instance_id, socket_path, pid) = {
      let descriptor = resident.descriptor.lock().await;
      let Some(worker_instance_id) = descriptor
        .worker_instance_id
        .clone()
        .filter(|id| !id.is_empty())
      else {
        return Err(::core::convert::Into::into(anyhow!(
          "Direct transport requires an exact worker process identity"
        )));
      };
      (
        worker_instance_id,
        descriptor.socket_path.clone(),
        descriptor.pid,
      )
    };
    if !matches!(crate::lease::is_process_alive(pid as u32), Ok(true)) {
      return Err(anyhow!(
        "Direct transport worker process identity is not current"
      ));
    }
    let Some(socket_identity) = eukhe_platform::socket_identity(std::path::Path::new(&socket_path))
    else {
      return Err(::core::convert::Into::into(anyhow!(
        "Direct transport requires an exact worker socket identity"
      )));
    };
    let grant = mint_grant(&worker_instance_id, &resident.worker_id, purpose);
    let registration = DaemonWorkerCommand::WorkerRegisterPeerTransport {
      id: None,
      grant: grant.clone(),
      rest: Map::default(),
    };
    let payload = serde_json::to_value(&registration)?;
    let response = self
      .route_command_typed(
        resident,
        "worker_register_peer_transport",
        payload,
        GRANT_REGISTRATION_TIMEOUT_MS,
        RouteAdmission::SupervisorInternal,
      )
      .await?;
    if !response.success {
      return Err(anyhow!(
        "{}",
        response
          .error
          .unwrap_or_else(|| "Peer transport grant is invalid".to_string())
      ));
    }
    Ok(DaemonPeerTransportTicket {
      purpose: grant.purpose.clone(),
      socket_path,
      socket_identity,
      worker_instance_id: grant.worker_instance_id.clone(),
      active_session_id: grant.active_session_id.clone(),
      grant_id: grant.grant_id.clone(),
      token: grant.token.clone(),
      expires_at: grant.expires_at.clone(),
    })
  }

  pub(crate) async fn require_available_worker_client(
    &self,
    resident: &std::sync::Arc<ResidentWorker>,
  ) -> Result<()> {
    let connected = resident.cmd_tx.lock().await.is_some();
    let lifecycle = resident.descriptor.lock().await.lifecycle;
    let stopping = self.is_stopping(resident);
    let route = resident.route_state();
    let available = connected && lifecycle == DaemonWorkerLifecycle::Ready && !stopping;
    if !available {
      let report = if connected {
        route
      } else {
        crate::supervisor::registry::RoutePhase::Disconnected
      };
      return Err(anyhow!(
        "Session worker is {}",
        effective_worker_state(report, lifecycle, stopping)
      ));
    }
    if !route.is_ready() {
      return Err(anyhow!("Session worker is starting"));
    }
    Ok(())
  }
}

fn ticket_response(
  command_id: &str,
  type_name: &str,
  result: Result<DaemonPeerTransportTicket>,
) -> DaemonResponse {
  (result).map_or_else(
    |error| response_failure(Some(command_id), type_name, &error.to_string(), None),
    |ticket| {
      response_success(
        Some(command_id),
        type_name,
        serde_json::to_value(&ticket).ok(),
      )
    },
  )
}

pub(crate) fn effective_worker_state(
  route: crate::supervisor::registry::RoutePhase,
  lifecycle: DaemonWorkerLifecycle,
  stopping: bool,
) -> &'static str {
  if stopping {
    "stopping"
  } else if lifecycle == DaemonWorkerLifecycle::Failed {
    "failed"
  } else {
    match route {
      crate::supervisor::registry::RoutePhase::Disconnected => match lifecycle {
        DaemonWorkerLifecycle::Starting => "starting",
        DaemonWorkerLifecycle::Ready | DaemonWorkerLifecycle::Recovering => "recovering",
        DaemonWorkerLifecycle::Stopping => "stopping",
        DaemonWorkerLifecycle::Failed => "failed",
      },
      crate::supervisor::registry::RoutePhase::Connected { .. } => match lifecycle {
        DaemonWorkerLifecycle::Starting => "starting",
        DaemonWorkerLifecycle::Ready => "ready",
        DaemonWorkerLifecycle::Recovering => "recovering",
        DaemonWorkerLifecycle::Stopping => "stopping",
        DaemonWorkerLifecycle::Failed => "failed",
      },
      crate::supervisor::registry::RoutePhase::Retired => "stopping",
    }
  }
}

fn mint_grant(
  worker_instance_id: &str,
  active_session_id: &str,
  purpose: PeerGrantPurpose,
) -> DaemonWorkerPeerGrant {
  DaemonWorkerPeerGrant {
    grant_id: uuid::Uuid::new_v4().to_string(),
    token: uuid::Uuid::new_v4().simple().to_string(),
    expires_at: util::iso_from_unix_ms(util::now_ms() + PEER_TRANSPORT_GRANT_TTL_MS),
    purpose: purpose.as_str().to_string(),
    worker_instance_id: worker_instance_id.to_string(),
    active_session_id: active_session_id.to_string(),
    issuer_generation: format!("sup:{}", std::process::id()),
  }
}

#[cfg(test)]
mod tests;
