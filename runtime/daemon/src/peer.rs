use crate::worker::OutboundType;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use eukhe_types::daemon::{
  is_session_plane_daemon_command, DaemonPeerCommand, DaemonWorkerCommand, DaemonWorkerPeerGrant,
};
use serde_json::Value;

use crate::protocol::{response_failure, response_success, DaemonResponse};
use crate::util::iso_to_unix_ms;
use crate::worker::AuthOutcome;
use crate::worker::Worker;

pub(crate) const PEER_GRANT_TTL_LIMIT_MS: i64 = 30_000;
pub(crate) const PEER_GRANT_LIMIT: usize = 1024;

pub(crate) const PEER_AUTH_FAILED: &str = "Peer authentication failed";
pub(crate) const PEER_GRANT_INVALID: &str = "Peer transport grant is invalid";
pub(crate) const PEER_COMMAND_NOT_ALLOWED: &str =
  "Command is not allowed on this direct peer transport";

pub(crate) const PEER_PURPOSE_SESSION_CLIENT: &str = "session_client";
pub(crate) const PEER_PURPOSE_WORKER: &str = "worker";

pub(crate) fn peer_purpose_valid(purpose: &str) -> bool {
  purpose == PEER_PURPOSE_SESSION_CLIENT || purpose == PEER_PURPOSE_WORKER
}

#[derive(Debug, Clone)]
pub(crate) enum ConnectionRole {
  Unauthenticated,
  Supervisor { generation: String },
  SessionClient { session: Arc<PeerSession> },
  PeerWorker { session: Arc<PeerSession> },
}

impl ConnectionRole {
  pub(crate) fn streams(&self, outbound_type: OutboundType) -> bool {
    match self {
      ConnectionRole::Supervisor { .. } => true,
      ConnectionRole::SessionClient { session } => {
        session.is_attached()
          && match outbound_type {
            OutboundType::StateTreeUpdate
            | OutboundType::CronChanged
            | OutboundType::EditorPermission => false,
            OutboundType::Response
            | OutboundType::SessionEvent
            | OutboundType::SideQuestionEvent
            | OutboundType::HeartbeatsChanged => true,
          }
      }
      ConnectionRole::Unauthenticated | ConnectionRole::PeerWorker { .. } => false,
    }
  }
}

#[derive(Debug)]
pub(crate) struct PeerSession {
  pub(crate) grant: DaemonWorkerPeerGrant,
  attached: AtomicBool,
}

impl PeerSession {
  fn new(grant: DaemonWorkerPeerGrant) -> Self {
    PeerSession {
      grant,
      attached: AtomicBool::new(false),
    }
  }

  pub(crate) fn is_attached(&self) -> bool {
    self.attached.load(Ordering::SeqCst)
  }

  pub(crate) fn mark_attached(&self) {
    self.attached.store(true, Ordering::SeqCst);
  }

  pub(crate) fn mark_detached(&self) {
    self.attached.store(false, Ordering::SeqCst);
  }
}

pub(crate) struct GrantContext {
  pub(crate) worker_instance_id: String,
  pub(crate) active_session_id: String,
  pub(crate) session_created: bool,
}

#[derive(Default)]
pub(crate) struct PeerGrantStore {
  grants: Mutex<HashMap<String, DaemonWorkerPeerGrant>>,
}

impl PeerGrantStore {
  pub(crate) fn new() -> Self {
    Self::default()
  }

  pub(crate) fn register(
    &self,
    grant: DaemonWorkerPeerGrant,
    context: &GrantContext,
    issuer_generation: &str,
    now_ms: u64,
  ) -> Result<(), &'static str> {
    let mut grants = self.grants.lock().unwrap();
    let now = now_ms as i64;
    grants.retain(|_, pending| {
      if let Some(expires) = iso_to_unix_ms(&pending.expires_at) {
        expires as i64 > now
      } else {
        false
      }
    });
    let expires = iso_to_unix_ms(&grant.expires_at).map(|ms| ms as i64);
    let valid_expiry =
      matches!(expires, Some(expires) if expires > now && expires - now <= PEER_GRANT_TTL_LIMIT_MS);
    let known_session =
      context.session_created && grant.active_session_id == context.active_session_id;
    if !peer_purpose_valid(&grant.purpose)
      || grant.grant_id.is_empty()
      || grant.token.is_empty()
      || grant.worker_instance_id != context.worker_instance_id
      || !known_session
      || grants.len() >= PEER_GRANT_LIMIT
      || !valid_expiry
      || grant.issuer_generation != issuer_generation
    {
      return Err(PEER_GRANT_INVALID);
    }
    grants.insert(grant.grant_id.clone(), grant);
    Ok(())
  }

  pub(crate) fn authenticate(
    &self,
    presented: &DaemonPeerCommand,
    context: &GrantContext,
    now_ms: u64,
  ) -> Result<DaemonWorkerPeerGrant, &'static str> {
    let DaemonPeerCommand::PeerAuth {
      grant_id,
      token,
      worker_instance_id,
      purpose,
      ..
    } = presented;
    let burned = self.grants.lock().unwrap().remove(grant_id);
    let Some(grant) = burned else {
      return Err(PEER_AUTH_FAILED);
    };
    let expires_ok = matches!(iso_to_unix_ms(&grant.expires_at), Some(expires) if expires > now_ms);
    let token_ok = grant_token_matches(token, &grant.token);
    let instance_ok = worker_instance_id.as_str() == grant.worker_instance_id.as_str()
      && grant.worker_instance_id == context.worker_instance_id;
    if token_ok
      && instance_ok
      && purpose.as_str() == grant.purpose.as_str()
      && peer_purpose_valid(&grant.purpose)
      && expires_ok
    {
      return Ok(grant);
    }
    Err(PEER_AUTH_FAILED)
  }
}

fn grant_token_matches(presented: &str, expected: &str) -> bool {
  use sha2::{Digest, Sha256};
  let presented = Sha256::digest(presented.as_bytes());
  let expected = Sha256::digest(expected.as_bytes());
  constant_time_eq(&presented, &expected)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
  if a.len() != b.len() {
    return false;
  }
  let mut difference = 0u8;
  for (left, right) in a.iter().zip(b.iter()) {
    difference |= left ^ right;
  }
  difference == 0
}

pub(crate) fn parse_peer_auth(payload: &Value) -> Result<DaemonPeerCommand, &'static str> {
  serde_json::from_value::<DaemonPeerCommand>(payload.clone()).map_err(|_| PEER_AUTH_FAILED)
}

pub(crate) fn parse_grant_registration(
  payload: &Value,
) -> Result<DaemonWorkerCommand, &'static str> {
  serde_json::from_value::<DaemonWorkerCommand>(payload.clone()).map_err(|_| PEER_GRANT_INVALID)
}

pub(crate) fn worker_peer_command_allowed(
  command_type: &str,
  payload: &Value,
  grant: &DaemonWorkerPeerGrant,
) -> bool {
  command_type == "worker_deliver_message"
    && payload.get("targetActiveSessionId").and_then(Value::as_str)
      == Some(grant.active_session_id.as_str())
}

pub(crate) fn peer_command_allowed(
  command_type: &str,
  payload: &Value,
  grant: &DaemonWorkerPeerGrant,
) -> bool {
  is_session_plane_daemon_command(command_type)
    && payload.get("activeSessionId").and_then(Value::as_str)
      == Some(grant.active_session_id.as_str())
}

pub(crate) fn peer_auth_success_data(grant: &DaemonWorkerPeerGrant) -> Value {
  serde_json::json!({
      "workerInstanceId": grant.worker_instance_id,
      "activeSessionId": grant.active_session_id,
      "purpose": grant.purpose,
  })
}

impl Worker {
  pub(crate) async fn handle_peer_auth(
    self: &Arc<Self>,
    payload: &Value,
    request_id: &str,
    role: &Arc<Mutex<ConnectionRole>>,
    sink: &crate::worker::ConnectionSink,
  ) -> AuthOutcome {
    let presentation = match parse_peer_auth(payload) {
      Ok(presentation) => presentation,
      Err(reason) => {
        let failure = response_failure(Some(request_id), "peer_auth", reason, None);
        self.write_response_frame(sink, request_id, failure).await;
        return AuthOutcome::Failed;
      }
    };
    let context = self.grant_context();
    match self
      .peer_grants
      .authenticate(&presentation, &context, crate::util::now_ms())
    {
      Ok(grant) => {
        let session = Arc::new(PeerSession::new(grant.clone()));
        *role.lock().unwrap() = if grant.purpose == PEER_PURPOSE_WORKER {
          ConnectionRole::PeerWorker {
            session: Arc::clone(&session),
          }
        } else {
          ConnectionRole::SessionClient {
            session: Arc::clone(&session),
          }
        };
        let success = response_success(
          Some(request_id),
          "peer_auth",
          Some(peer_auth_success_data(&grant)),
        );
        self.write_response_frame(sink, request_id, success).await;
        AuthOutcome::Authenticated
      }
      Err(reason) => {
        let failure = response_failure(Some(request_id), "peer_auth", reason, None);
        self.write_response_frame(sink, request_id, failure).await;
        AuthOutcome::Failed
      }
    }
  }

  pub(crate) fn handle_worker_register_peer_transport(
    &self,
    payload: &Value,
    issuer_generation: &str,
  ) -> DaemonResponse {
    const COMMAND: &str = "worker_register_peer_transport";
    let grant = match parse_grant_registration(payload) {
      Ok(eukhe_types::daemon::DaemonWorkerCommand::WorkerRegisterPeerTransport {
        grant, ..
      }) => grant,
      Ok(_) => {
        return response_failure(None, COMMAND, PEER_GRANT_INVALID, None);
      }
      Err(reason) => {
        return response_failure(None, COMMAND, reason, None);
      }
    };
    let context = self.grant_context();
    match self
      .peer_grants
      .register(grant, &context, issuer_generation, crate::util::now_ms())
    {
      Ok(()) => response_success(None, COMMAND, None),
      Err(reason) => response_failure(None, COMMAND, reason, None),
    }
  }

  fn grant_context(&self) -> GrantContext {
    let core = self.core.lock().unwrap();
    GrantContext {
      worker_instance_id: self.config.worker_instance_id.clone(),
      active_session_id: self.config.active_session_id.clone(),
      session_created: core.created,
    }
  }
}
#[cfg(test)]
#[path = "peer_tests.rs"]
mod tests;
