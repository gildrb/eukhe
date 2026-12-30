use std::sync::Arc;

use serde_json::{json, Value};

use eukhe_types::daemon::DaemonWorkerLifecycle;

use crate::descriptor::persist_worker;
use crate::supervisor::registry::ResidentWorker;
use crate::supervisor::{Supervisor, ROUTE_TIMEOUT_MS};
use crate::transport::backpressure::RouteAdmission;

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
      .resolve_session(selector)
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
    let mut descriptor = resident.descriptor.lock().await;
    if descriptor.owner_client_id.as_deref() != Some(effective_client_id) {
      anyhow::bail!("Session is not owned by this client");
    }
    if self.is_stopping(&resident) {
      anyhow::bail!("Session worker is stopping; retry after it finishes");
    }
    Self::commit_stop_tombstone(
      &resident,
      &mut descriptor,
      crate::supervisor::stop_cleanup::StopIntent::PreserveArchive,
    )
    .map_err(|error| anyhow::anyhow!("Failed to persist the session stop: {error:#}"))?;
    drop(descriptor);
    self.finish_committed_shutdown(&resident).await;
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
    let last_error = {
      let mut descriptor = resident.descriptor.lock().await;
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
      if self.is_stopping(&resident) {
        anyhow::bail!("Session worker is stopping; retry after it finishes");
      }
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
    resident.restart_budget.lock().await.clear();
    let connected = resident.route_state().is_connected();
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
mod tests;
