use std::sync::{Arc, Mutex};

use eukhe_types::daemon::SessionEvent;

use super::summary::emit_worker_event_with;
use super::{EventPump, SessionCore, Worker};

impl Worker {
  pub(crate) async fn follow_memory_updates(
    &self,
    memory: Option<&eukhe_core::session::memory::Memory>,
  ) {
    let task = memory.map(|memory| {
      tokio::spawn(forward_memory_updates(
        memory.clone(),
        Arc::clone(&self.core),
        Arc::clone(&self.events),
      ))
    });
    super::lifecycle::replace_forwarder(&self.memory_updates, task).await;
  }

  pub(crate) async fn stop_memory_updates(&self) {
    self.follow_memory_updates(None).await;
  }
}

async fn forward_memory_updates(
  memory: eukhe_core::session::memory::Memory,
  core: Arc<Mutex<SessionCore>>,
  events: Arc<EventPump>,
) {
  let mut updates = match memory.subscribe().await {
    Ok(updates) => updates,
    Err(error) => {
      eprintln!("eukhe-daemon worker: subscribing to chat memory updates failed: {error:#}");
      return;
    }
  };
  loop {
    match updates.next().await {
      Ok(update) => {
        emit_worker_event_with(&core, &events, SessionEvent::MemoryUpdate { update });
      }
      Err(error) => {
        eprintln!("eukhe-daemon worker: chat memory updates stopped: {error:#}");
        return;
      }
    }
  }
}
