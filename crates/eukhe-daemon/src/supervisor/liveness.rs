use eukhe_types::daemon::WorkerLiveness;

use super::{json, response_success, DaemonResponse, Ordering, Supervisor};

impl Supervisor {
  /// Answer the verdict for `selector` without routing to its worker.
  /// No resident is `Gone`; a resident whose process lives is `Live`
  /// (a stopping worker included, until its process is gone); a dead
  /// process the supervisor is still relaunching is `Recovering`, and
  /// one it stopped or gave up on is `Gone`.
  #[tracing::instrument(skip(self))]
  pub(super) async fn handle_get_worker_liveness(
    &self,
    command_id: &str,
    type_name: &str,
    selector: &str,
  ) -> DaemonResponse {
    let resident = if let Ok(resident) = self.registry.resolve(selector).await {
      Some(resident)
    } else {
      self.binding_target(selector).await
    };
    let liveness = if let Some(resident) = resident {
      {
        let (pid, start_id) = {
          let descriptor = resident.descriptor.lock().await;
          (
            u32::try_from(descriptor.pid).unwrap_or(0),
            descriptor.process_start_id.clone(),
          )
        };
        // The lease's owner rule: a provably dead or recycled pid
        // is gone; an unobservable one counts as alive.
        let alive = crate::lease::is_process_alive(pid).unwrap_or(true)
          && start_id.as_deref().is_none_or(|expected| {
            crate::lease::get_process_start_id(pid).is_none_or(|current| current == expected)
          });
        let stopped = resident.route_state().retired
          || resident.intentional_stop.load(Ordering::SeqCst)
          || self.shutting_down.load(Ordering::SeqCst);
        match (alive, stopped) {
          (true, _) => WorkerLiveness::Live,
          (false, false) => WorkerLiveness::Recovering,
          (false, true) => WorkerLiveness::Gone,
        }
      }
    } else {
      WorkerLiveness::Gone
    };
    response_success(
      Some(command_id),
      type_name,
      Some(json!({ "liveness": liveness })),
    )
  }
}

#[cfg(test)]
#[path = "liveness_tests.rs"]
mod tests;
