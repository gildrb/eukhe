use std::sync::Arc;

use serde_json::{json, Value};

use eukhe_types::daemon::DaemonWorkerLifecycle;

use crate::backpressure::RouteAdmission;
use crate::descriptor::persist_worker;
use crate::registry::ResidentWorker;
use crate::supervisor::{Supervisor, ROUTE_TIMEOUT_MS};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Unknown active session: {selector}")]
pub(crate) struct UnknownActiveSession {
  pub(crate) selector: String,
}

impl Supervisor {
  async fn resolve_retry_target(
    &self,
    selector: &str,
  ) -> Result<Arc<ResidentWorker>, UnknownActiveSession> {
    for resident in self.registry.list().await {
      if resident.identity_quarantined() {
        continue;
      }
      let matches = {
        let descriptor = resident.descriptor.lock().await;
        descriptor.root_active_session_id == selector
          || descriptor.root_session_id.as_deref() == Some(selector)
      };
      if matches {
        return Ok(resident);
      }
    }
    self
      .registry
      .resolve(selector)
      .await
      .map_err(|_| UnknownActiveSession {
        selector: selector.to_owned(),
      })
  }

  pub(crate) async fn handle_complete_owned_session(
    self: &Arc<Self>,
    active_session_id: &str,
    effective_client_id: &str,
  ) -> anyhow::Result<Option<Value>> {
    let resident = self.resolve_retry_target(active_session_id).await?;
    let matches_owner = {
      let descriptor = resident.descriptor.lock().await;
      descriptor.owner_client_id.as_deref() == Some(effective_client_id)
    };
    if !matches_owner {
      anyhow::bail!("Session is not owned by this client");
    }
    self
      .stop_worker(&resident)
      .await
      .map_err(|error| anyhow::anyhow!("Failed to persist the session stop: {error:#}"))?;
    Ok(None)
  }

  pub(crate) async fn handle_promote_owned_session(
    self: &Arc<Self>,
    active_session_id: &str,
    effective_client_id: &str,
  ) -> anyhow::Result<Option<Value>> {
    let resident = self.resolve_retry_target(active_session_id).await?;
    self
      .promote_owned_worker(&resident, effective_client_id)
      .await?;
    Ok(self.retry_summary(&resident).await)
  }

  pub(crate) async fn handle_retry_worker(
    self: &Arc<Self>,
    active_session_id: &str,
    effective_client_id: &str,
  ) -> anyhow::Result<Option<Value>> {
    let resident = self.resolve_retry_target(active_session_id).await?;
    {
      let descriptor = resident.descriptor.lock().await;
      if descriptor
        .owner_client_id
        .as_deref()
        .is_some_and(|owner| owner != effective_client_id)
      {
        return Err(
          UnknownActiveSession {
            selector: active_session_id.to_owned(),
          }
          .into(),
        );
      }
    }
    if self.is_stopping(&resident) {
      anyhow::bail!("Session worker is stopping; retry after it finishes");
    }
    let last_error = {
      let mut descriptor = resident.descriptor.lock().await;
      let old_stop_requested_at = descriptor.stop_requested_at.take();
      let old_archive_on_stop = descriptor.archive_on_stop;
      let old_consecutive_failures = descriptor.consecutive_failures;
      let old_lifecycle = descriptor.lifecycle;
      descriptor.archive_on_stop = None;
      descriptor.consecutive_failures = 0;
      descriptor.lifecycle = DaemonWorkerLifecycle::Recovering;
      if let Err(error) = persist_worker(&resident.descriptor_path, &descriptor) {
        descriptor.stop_requested_at = old_stop_requested_at;
        descriptor.archive_on_stop = old_archive_on_stop;
        descriptor.consecutive_failures = old_consecutive_failures;
        descriptor.lifecycle = old_lifecycle;
        anyhow::bail!("Failed to persist worker recovery: {error:#}");
      }
      descriptor.last_error.clone()
    };
    resident
      .intentional_stop
      .store(false, std::sync::atomic::Ordering::SeqCst);
    resident.restart_budget.lock().await.clear();
    let connected = resident.route_state().connected;
    if connected {
      let mut descriptor = resident.descriptor.lock().await;
      descriptor.lifecycle = DaemonWorkerLifecycle::Ready;
      if let Err(error) = persist_worker(&resident.descriptor_path, &descriptor) {
        descriptor.lifecycle = DaemonWorkerLifecycle::Recovering;
        drop(descriptor);
        anyhow::bail!("Failed to persist worker readiness: {error:#}");
      }
    } else {
      match self.relaunch_worker(&resident).await {
        Ok(child) => {
          self.spawn_monitor(Arc::clone(&resident), Some(child), /*adopted_pid*/ 0);
        }
        Err(error) => {
          return Err(last_error.map_or(error, anyhow::Error::msg));
        }
      }
    }
    let lifecycle = resident.descriptor.lock().await.lifecycle;
    if lifecycle != DaemonWorkerLifecycle::Ready {
      return Err(anyhow::Error::msg(
        last_error.unwrap_or_else(|| "Session worker recovery failed".to_owned()),
      ));
    }
    Ok(self.retry_summary(&resident).await)
  }

  async fn retry_summary(&self, resident: &Arc<ResidentWorker>) -> Option<Value> {
    match self
      .route_command_typed(
        resident,
        "get_state",
        json!({}),
        ROUTE_TIMEOUT_MS,
        RouteAdmission::Control,
      )
      .await
    {
      Ok(response) if response.success => response.data,
      _ => None,
    }
  }
}

#[cfg(test)]
mod tests {
  use std::sync::Arc;

  use eukhe_types::daemon::{DaemonWorkerDescriptor, DaemonWorkerLifecycle};
  use serde_json::json;

  use crate::registry::ResidentWorker;
  use crate::supervisor::Supervisor;
  use crate::supervisor_roster::WorkerRosterDelta;

  async fn supervisor_with_stale_identity(dir: &std::path::Path) -> Arc<Supervisor> {
    let supervisor = Arc::new(
      Supervisor::new(crate::supervisor::SupervisorOptions {
        socket_path: dir.join("daemon.sock"),
        agent_dir: dir.join("agent"),
      })
      .expect("supervisor"),
    );
    let descriptor: DaemonWorkerDescriptor = serde_json::from_value(json!({
        "version": 2,
        "workerId": "w-a",
        "pid": 0,
        "socketPath": "/tmp/none.sock",
        "recoveryJournalPath": "/tmp/none.jsonl",
        "supervisorSocketPath": "/tmp/none.sock",
        "authenticationToken": "token-a",
        "rootActiveSessionId": "w-a",
        "rootSessionId": "s0",
        "sessionFile": dir.join("s0.jsonl").to_string_lossy(),
        "createdAt": "2026-09-30T00:00:00Z",
        "updatedAt": "2026-09-30T00:00:00Z",
        "lifecycle": "ready",
        "createCommand": { "sessionPath": dir.join("s0.jsonl").to_string_lossy() },
        "consecutiveFailures": 0,
    }))
    .expect("descriptor");
    supervisor
      .registry
      .insert(ResidentWorker::new(
        "w-a".to_string(),
        descriptor,
        dir.join("w-a.json"),
      ))
      .await;
    supervisor
  }

  #[tokio::test]
  async fn the_owned_session_scan_refuses_a_quarantined_identity() {
    let dir = std::env::temp_dir().join(format!("pa-own-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let supervisor = supervisor_with_stale_identity(&dir).await;
    let resident = supervisor.registry.get("w-a").await.expect("resident");

    resident.mark_identity_quarantined();
    assert!(
      supervisor.resolve_retry_target("w-a").await.is_err(),
      "the quarantined address never serves the owned-session arms"
    );
    assert!(
      supervisor.resolve_retry_target("s0").await.is_err(),
      "the stale persisted durable id never reaches the worker"
    );

    let summary = json!({
        "id": "w-a",
        "lifecycle": "live",
        "activity": "idle",
        "isSessionActive": false,
        "activeSessionId": "w-a",
        "sessionId": "sA",
        "sessionFile": dir.join("a.jsonl").to_string_lossy(),
        "sessionName": "owned",
        "cwd": dir.to_string_lossy(),
        "rlmDepth": 0,
        "runtimeKind": "top-level",
        "messageCount": 1,
        "attachedClients": 0,
        "thinkingLevel": "default",
        "workerState": "ready",
    });
    let response = supervisor
      .handle_worker_roster_delta(
        "d",
        "worker_roster_delta",
        WorkerRosterDelta {
          worker_token: "token-a".to_string(),
          summary,
          removed: Vec::new(),
          sequence: Some(1),
          worker_instance_id: Some("i1".to_string()),
        },
      )
      .await;
    assert!(response.success, "the delta applied: {response:?}");

    let resolved = supervisor
      .resolve_retry_target("w-a")
      .await
      .expect("the address serves once reconciled");
    assert_eq!(
      resolved.descriptor.lock().await.root_session_id.as_deref(),
      Some("sA"),
      "the served identity is the reconciled one"
    );
    assert!(
      supervisor.resolve_retry_target("s0").await.is_err(),
      "the superseded durable id never resolves again"
    );
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[tokio::test]
  async fn a_disconnected_retry_relaunches_instead_of_trusting_the_installed_channel() {
    let dir = std::env::temp_dir().join(format!("pa-retry-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let supervisor = supervisor_with_stale_identity(&dir).await;
    let resident = supervisor.registry.get("w-a").await.expect("resident");
    let (cmd_tx, cmd_rx) = tokio::sync::mpsc::channel(1);
    let epoch = resident.note_connection_live();
    resident.install_command_channel(epoch, cmd_tx).await;
    resident.note_session_ready();
    resident.note_connection_lost(epoch);
    drop(cmd_rx);

    let result = supervisor.handle_retry_worker("w-a", "client").await;
    let response = crate::protocol::result_response(Some("retry-1"), "retry_worker", result);
    let (lines, stop) = crate::protocol::local_reply(&response);
    assert!(!stop);
    assert_eq!(
      lines[0].get("success"),
      Some(&json!(false)),
      "the failed relaunch surfaces its error: {lines:?}"
    );
    assert_eq!(
      resident.descriptor.lock().await.lifecycle,
      DaemonWorkerLifecycle::Recovering,
      "the failed relaunch leaves the worker recovering"
    );
    let _ = std::fs::remove_dir_all(&dir);
  }
}
