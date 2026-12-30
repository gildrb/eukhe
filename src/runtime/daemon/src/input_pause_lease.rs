use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};

use crate::protocol::{local_reply, response_failure, response_success};
use crate::supervisor::{Supervisor, ROUTE_TIMEOUT_MS};
use crate::transport::backpressure::RouteAdmission;

pub(crate) struct ClientConnectionState {
  connection_id: String,
  closed: AtomicBool,
  pause_route: tokio::sync::Mutex<()>,
  pause_epoch: AtomicU64,
  detaching_sessions: std::sync::Mutex<HashSet<String>>,
  pub(crate) prompt_admissions: Arc<crate::prompt_admission::PromptAdmissionTable>,
}

impl ClientConnectionState {
  pub(crate) fn new() -> Self {
    ClientConnectionState {
      connection_id: uuid::Uuid::new_v4().to_string(),
      closed: AtomicBool::new(false),
      pause_route: tokio::sync::Mutex::new(()),
      pause_epoch: AtomicU64::new(0),
      detaching_sessions: std::sync::Mutex::new(HashSet::new()),
      prompt_admissions: Arc::default(),
    }
  }

  pub(crate) fn connection_id(&self) -> &str {
    &self.connection_id
  }

  fn pause_epoch(&self) -> u64 {
    self.pause_epoch.load(Ordering::SeqCst)
  }

  fn bump_pause_epoch(&self) {
    self.pause_epoch.fetch_add(1, Ordering::SeqCst);
  }

  fn is_detaching(&self, active_session_id: &str) -> bool {
    self.closed.load(Ordering::SeqCst)
      || self
        .detaching_sessions
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains(active_session_id)
  }

  fn mark_detaching(&self, sessions: impl IntoIterator<Item = String>) {
    let mut detaching = self
      .detaching_sessions
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    for session in sessions {
      detaching.insert(session);
    }
  }

  fn clear_detaching(&self, sessions: impl IntoIterator<Item = String>) {
    let mut detaching = self
      .detaching_sessions
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    for session in sessions {
      detaching.remove(&session);
    }
  }
}

impl Default for ClientConnectionState {
  fn default() -> Self {
    Self::new()
  }
}

#[derive(Debug, Clone)]
pub(crate) struct SupervisorPauseEntry {
  owner_connection_id: String,
  worker_id: String,
  active_session_id: String,
  requested_active_session_id: String,
  lease_key: String,
}

impl Supervisor {
  pub(crate) async fn handle_acquire_session_input_pause(
    self: &Arc<Self>,
    connection: &Arc<ClientConnectionState>,
    command: &eukhe_types::daemon::DaemonCommand,
    effective_client_id: &str,
    command_id: &str,
    type_name: &str,
  ) -> (Vec<Value>, bool) {
    let eukhe_types::daemon::DaemonCommand::AcquireSessionInputPause {
      active_session_id,
      lease_key,
      ..
    } = command
    else {
      return Self::pause_failure(command_id, type_name, "invalid command");
    };
    if connection.is_detaching(active_session_id) {
      return Self::pause_failure(
        command_id,
        type_name,
        &format!("Session is detaching: {active_session_id}"),
      );
    }
    let Ok(resident) = self.resolve_session(active_session_id).await else {
      return Self::pause_failure(
        command_id,
        type_name,
        &format!("Unknown active session: {active_session_id}"),
      );
    };
    let _route = connection.pause_route.lock().await;
    let resolved = resident.worker_id.clone();
    if connection.is_detaching(active_session_id) || connection.is_detaching(&resolved) {
      return Self::pause_failure(
        command_id,
        type_name,
        &format!("Session is detaching: {active_session_id}"),
      );
    }
    let owner_connection = connection.connection_id().to_string();
    let owner_client = effective_client_id.to_string();
    {
      let pauses = self.input_pauses.leases.lock().await;
      for (pause_id, entry) in pauses.iter() {
        if entry.owner_connection_id == owner_connection
          && entry.worker_id == resident.worker_id
          && entry.active_session_id == resolved
          && entry.lease_key == *lease_key
        {
          return Self::pause_success(command_id, type_name, pause_id);
        }
      }
    }
    let epoch = connection.pause_epoch();
    let rewritten_lease =
      serde_json::to_string(&json!([owner_connection, owner_client, lease_key]))
        .expect("lease key serializes");
    let payload = json!({
        "activeSessionId": resolved,
        "leaseKey": rewritten_lease,
        "clientId": owner_connection,
    });
    let mut response = match self
      .route_command_typed(
        &resident,
        "acquire_session_input_pause",
        payload,
        ROUTE_TIMEOUT_MS,
        RouteAdmission::ClientRequest,
      )
      .await
    {
      Ok(response) => response,
      Err(error) => {
        return Self::pause_failure(command_id, type_name, &error.to_string());
      }
    };
    response.id = Some(command_id.to_string());
    if !response.success {
      return local_reply(&response);
    }
    let Some(pause_id) = response
      .data
      .as_ref()
      .and_then(|data| data.get("pauseId"))
      .and_then(Value::as_str)
      .map(str::to_string)
    else {
      return Self::pause_failure(
        command_id,
        type_name,
        "Worker returned an invalid session input pause id",
      );
    };
    let invalidated = connection.pause_epoch() != epoch;
    self.input_pauses.leases.lock().await.insert(
      pause_id.clone(),
      SupervisorPauseEntry {
        owner_connection_id: owner_connection,
        worker_id: resident.worker_id.clone(),
        active_session_id: resolved,
        requested_active_session_id: active_session_id.clone(),
        lease_key: lease_key.clone(),
      },
    );
    if invalidated {
      return Self::pause_failure(
        command_id,
        type_name,
        "Session input pause acquisition was invalidated before completion",
      );
    }
    local_reply(&response)
  }

  pub(crate) async fn handle_release_session_input_pause(
    self: &Arc<Self>,
    connection: &Arc<ClientConnectionState>,
    command: &eukhe_types::daemon::DaemonCommand,
    command_id: &str,
    type_name: &str,
  ) -> (Vec<Value>, bool) {
    let eukhe_types::daemon::DaemonCommand::ReleaseSessionInputPause {
      active_session_id,
      pause_id,
      ..
    } = command
    else {
      return Self::pause_failure(command_id, type_name, "invalid command");
    };
    let _route = connection.pause_route.lock().await;
    let pauses = self.input_pauses.leases.lock().await;
    let Some(entry) = pauses.get(pause_id).cloned() else {
      drop(pauses);
      return Self::pause_plain_success(command_id, type_name);
    };
    if entry.owner_connection_id != connection.connection_id() {
      drop(pauses);
      return Self::pause_failure(
        command_id,
        type_name,
        &format!("Session input pause is owned by another client: {pause_id}"),
      );
    }
    if *active_session_id != entry.active_session_id
      && *active_session_id != entry.requested_active_session_id
    {
      drop(pauses);
      return Self::pause_failure(
        command_id,
        type_name,
        &format!("Session input pause belongs to another session: {pause_id}"),
      );
    }
    drop(pauses);
    let Some(resident) = self.registry.get(&entry.worker_id).await else {
      self.input_pauses.leases.lock().await.remove(pause_id);
      return Self::pause_plain_success(command_id, type_name);
    };
    let payload = json!({
        "activeSessionId": entry.active_session_id,
        "pauseId": pause_id,
        "clientId": entry.owner_connection_id,
    });
    let response = self
      .route_command_typed(
        &resident,
        "release_session_input_pause",
        payload,
        ROUTE_TIMEOUT_MS,
        RouteAdmission::ClientRequest,
      )
      .await;
    let mut response = match response {
      Ok(response) => response,
      Err(error) => {
        return Self::pause_failure(command_id, type_name, &error.to_string());
      }
    };
    response.id = Some(command_id.to_string());
    if response.success {
      self.input_pauses.leases.lock().await.remove(pause_id);
    }
    local_reply(&response)
  }

  pub(crate) fn begin_detach_pause_bookkeeping(
    connection: &Arc<ClientConnectionState>,
    active_session_id: Option<&str>,
    attached: &[String],
  ) -> Vec<String> {
    let sessions: Vec<String> = if let Some(selector) = active_session_id {
      vec![selector.to_string()]
    } else {
      attached.to_vec()
    };
    connection.mark_detaching(sessions.clone());
    connection.bump_pause_epoch();
    sessions
  }

  pub(crate) async fn release_client_pauses_for_sessions(
    &self,
    connection: &Arc<ClientConnectionState>,
    sessions: &[String],
  ) {
    let _route = connection.pause_route.lock().await;
    let entries: Vec<(String, SupervisorPauseEntry)> = self
      .input_pauses
      .leases
      .lock()
      .await
      .iter()
      .filter(|(_, entry)| {
        entry.owner_connection_id == connection.connection_id()
          && (sessions.is_empty()
            || sessions.contains(&entry.active_session_id)
            || sessions.contains(&entry.requested_active_session_id))
      })
      .map(|(pause_id, entry)| (pause_id.clone(), entry.clone()))
      .collect();
    for (pause_id, entry) in entries {
      if let Some(resident) = self.registry.get(&entry.worker_id).await {
        let payload = json!({
            "activeSessionId": entry.active_session_id,
            "pauseId": pause_id,
            "clientId": entry.owner_connection_id,
            "detached": true,
        });
        let released = self
          .route_command_typed(
            &resident,
            "release_session_input_pause",
            payload,
            ROUTE_TIMEOUT_MS,
            RouteAdmission::SupervisorInternal,
          )
          .await
          .is_ok_and(|response| response.success);
        if released {
          self.input_pauses.leases.lock().await.remove(&pause_id);
          continue;
        }
      }
      self.input_pauses.leases.lock().await.remove(&pause_id);
    }
  }

  pub(crate) fn clear_detaching_after_reattach(
    connection: &Arc<ClientConnectionState>,
    sessions: &[String],
  ) {
    connection.clear_detaching(sessions.iter().cloned());
  }

  pub(crate) async fn release_all_client_pauses(&self, connection: &Arc<ClientConnectionState>) {
    connection.closed.store(true, Ordering::SeqCst);
    connection.bump_pause_epoch();
    self
      .release_client_pauses_for_sessions(connection, &[])
      .await;
  }

  fn pause_failure(command_id: &str, type_name: &str, error: &str) -> (Vec<Value>, bool) {
    local_reply(&response_failure(Some(command_id), type_name, error, None))
  }

  fn pause_success(command_id: &str, type_name: &str, pause_id: &str) -> (Vec<Value>, bool) {
    local_reply(&response_success(
      Some(command_id),
      type_name,
      Some(json!({ "pauseId": pause_id })),
    ))
  }

  fn pause_plain_success(command_id: &str, type_name: &str) -> (Vec<Value>, bool) {
    local_reply(&response_success(Some(command_id), type_name, None))
  }
}

#[derive(Debug, Default)]
pub(crate) struct SupervisorPauseTable {
  pub(crate) leases: tokio::sync::Mutex<HashMap<String, SupervisorPauseEntry>>,
}

#[cfg(test)]
mod tests {
  use super::*;

  #[tokio::test]
  async fn disconnect_waits_for_the_in_flight_worker_lease_and_refuses_late_requests() {
    let dir = tempfile::tempdir().expect("supervisor directory");
    let supervisor = Arc::new(
      Supervisor::new(crate::supervisor::SupervisorOptions {
        socket_path: dir.path().join("daemon.sock"),
        agent_dir: dir.path().join("agent"),
      })
      .expect("supervisor"),
    );
    let connection = Arc::new(ClientConnectionState::new());
    let route = connection.pause_route.lock().await;
    let disconnect = supervisor.release_all_client_pauses(&connection);
    tokio::pin!(disconnect);
    assert!(futures::poll!(&mut disconnect).is_pending());
    supervisor.input_pauses.leases.lock().await.insert(
      "in-flight".to_owned(),
      SupervisorPauseEntry {
        owner_connection_id: connection.connection_id().to_owned(),
        worker_id: "gone".to_owned(),
        active_session_id: "session".to_owned(),
        requested_active_session_id: "session".to_owned(),
        lease_key: "editor".to_owned(),
      },
    );
    drop(route);
    disconnect.await;
    assert!(supervisor.input_pauses.leases.lock().await.is_empty());
    let command = serde_json::from_value(json!({
      "type":"acquire_session_input_pause", "id":"late", "activeSessionId":"session", "leaseKey":"editor"
    })).expect("pause command");
    let (reply, _) = supervisor
      .handle_acquire_session_input_pause(
        &connection,
        &command,
        "editor",
        "late",
        "acquire_session_input_pause",
      )
      .await;
    assert_eq!(reply[0]["error"], "Session is detaching: session");
  }
}
