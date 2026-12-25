use std::sync::Arc;

use serde_json::{json, Value};

use eukhe_types::daemon::DaemonWorkerLifecycle;

use crate::backpressure::RouteAdmission;
use crate::descriptor::persist_worker;
use crate::registry::ResidentWorker;
use crate::supervisor::{Supervisor, ROUTE_TIMEOUT_MS};

/// No resident session answers to the selector.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Unknown active session: {selector}")]
pub(crate) struct UnknownActiveSession {
  pub(crate) selector: String,
}

impl Supervisor {
  /// Resolve the resident a `retry_worker` targets: the direct match on
  /// the root active session id or the root persisted session id (TS
  /// `direct`), then the generic selector resolution. This is the ONE
  /// descriptor-scan primitive behind the owned-session arms
  /// (`complete_owned_session`, `promote_owned_session`,
  /// `retry_worker`), so the boot-reconciliation quarantine fences
  /// HERE, by construction: a quarantined resident's descriptor never
  /// matches — a `retry_worker` with a superseded durable id must not
  /// reach the live-but-unreconciled worker (its summary would name the
  /// wrong session, and a disconnected one would RELAUNCH the stale
  /// persisted create path). The refusal reads as the unknown session —
  /// the conservative miss, never a route on the unreconciled identity.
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
    // The registry's miss is this refusal: the selector names no
    // resident the owned-session arms may reach.
    self
      .registry
      .resolve(selector)
      .await
      .map_err(|_| UnknownActiveSession {
        selector: selector.to_owned(),
      })
  }

  /// `complete_owned_session`: the owner stops its session worker (the
  /// TS ownership check, then `stopWorker`).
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

  /// `promote_owned_session`: the owner clears the ownership so the
  /// session outlives its creating client (TS `promoteOwnedWorker`).
  /// The response carries the session's public summary.
  pub(crate) async fn handle_promote_owned_session(
    self: &Arc<Self>,
    active_session_id: &str,
    effective_client_id: &str,
  ) -> anyhow::Result<Option<Value>> {
    let resident = self.resolve_retry_target(active_session_id).await?;
    self
      .promote_owned_worker(&resident, effective_client_id)
      .await?;
    // The fresh public summary (TS `publicSummary`).
    Ok(self.retry_summary(&resident).await)
  }

  /// `retry_worker`: the supervisor's manual recovery trigger (TS
  /// supervisor arm - the worker never sees it): clear the stop
  /// markers, reconnect or relaunch the worker, and answer the
  /// session's summary (`data: null` when none can be read).
  pub(crate) async fn handle_retry_worker(
    self: &Arc<Self>,
    active_session_id: &str,
    effective_client_id: &str,
  ) -> anyhow::Result<Option<Value>> {
    let resident = self.resolve_retry_target(active_session_id).await?;
    // The client access gate (TS `assertWorkerAccessibleToClient`): a
    // worker another client owns is invisible through this selector.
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
      // Relaunch may replace the diagnostic that led to this retry.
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

  /// The worker's current summary via `get_state` (`None` when the
  /// worker cannot answer - the TS arm answers `data: null` then).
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
#[path = "ownership_tests.rs"]
mod tests;
