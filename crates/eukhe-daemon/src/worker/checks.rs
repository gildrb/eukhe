use std::sync::{Arc, Mutex};

use eukhe_types::daemon::agent_tree::CheckProgress;
use eukhe_types::daemon::SessionEvent;
use tokio::sync::broadcast::{error::RecvError, Receiver};

use super::{emit_event_locked, lock_core, EventPump, SessionCore};

#[tracing::instrument(skip_all)]
pub(super) async fn forward_checks(
  mut checks: Receiver<CheckProgress>,
  epoch: u64,
  core: Arc<Mutex<SessionCore>>,
  events: Arc<EventPump>,
) {
  loop {
    match checks.recv().await {
      Ok(check) => {
        let mut core = lock_core(&core);
        if core.budget_epoch != epoch {
          return;
        }
        let text = check.text();
        emit_event_locked(
          &mut core,
          &events,
          SessionEvent::CheckUpdate { check, text },
        );
      }
      Err(RecvError::Lagged(_)) => {}
      Err(RecvError::Closed) => return,
    }
  }
}
