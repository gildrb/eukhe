use std::collections::HashMap;
use std::sync::{Arc, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use tokio::time::Instant;

use super::{ResidentWorker, SessionRegistry};
use crate::supervisor::Supervisor;

pub(crate) const OWNED_WORKER_DISCONNECT_GRACE: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct ClientOwnership {
  connections: HashMap<String, Option<String>>,
  workers: HashMap<String, OwnedWorker>,
}

enum Cleanup {
  Armed(tokio::task::AbortHandle),
  Expired(tokio::task::Id),
}

struct OwnedWorker {
  owner: String,
  resident: Weak<ResidentWorker>,
  cleanup: Option<Cleanup>,
}

impl OwnedWorker {
  fn cancel(&mut self) {
    if let Some(Cleanup::Armed(timer)) = self.cleanup.take() {
      timer.abort();
    }
  }

  fn arm(&mut self, supervisor: &Arc<Supervisor>, deadline: Instant) {
    let supervisor = Arc::downgrade(supervisor);
    let worker = self.resident.clone();
    let task = tokio::spawn(async move {
      tokio::time::sleep_until(deadline).await;
      if let (Some(supervisor), Some(resident)) = (supervisor.upgrade(), worker.upgrade()) {
        supervisor.expire_owned_worker(&resident).await;
      }
    });
    self.cleanup = Some(Cleanup::Armed(task.abort_handle()));
  }
}

impl Drop for OwnedWorker {
  fn drop(&mut self) {
    self.cancel();
  }
}

impl ClientOwnership {
  fn connected(&self, client_id: &str) -> bool {
    self
      .connections
      .values()
      .any(|id| id.as_deref() == Some(client_id))
  }

  fn release(&mut self, supervisor: &Arc<Supervisor>, owner: &str) {
    if !self.connected(owner) {
      let deadline = Instant::now() + OWNED_WORKER_DISCONNECT_GRACE;
      for worker in self
        .workers
        .values_mut()
        .filter(|worker| worker.owner == owner)
      {
        worker.arm(supervisor, deadline);
      }
    }
  }

  pub(super) fn remove(&mut self, worker_id: &str) {
    self.workers.remove(worker_id);
  }

  pub(super) fn clear(&mut self) {
    self.workers.clear();
  }
}

impl SessionRegistry {
  pub(super) fn clients(&self) -> MutexGuard<'_, ClientOwnership> {
    self.clients.lock().unwrap_or_else(PoisonError::into_inner)
  }

  pub(crate) fn connection_open(&self, connection_id: &str) -> bool {
    self.clients().connections.contains_key(connection_id)
  }

  #[cfg(test)]
  pub(crate) fn cleanup_armed(&self, resident: &Arc<ResidentWorker>) -> bool {
    self
      .clients()
      .workers
      .get(&resident.worker_id)
      .is_some_and(|worker| {
        worker.resident.as_ptr() == Arc::as_ptr(resident)
          && matches!(worker.cleanup, Some(Cleanup::Armed(_)))
      })
  }

  pub(crate) fn release_promoted_worker(&self, resident: &Arc<ResidentWorker>) {
    let mut clients = self.clients();
    if clients
      .workers
      .get(&resident.worker_id)
      .is_some_and(|worker| worker.resident.as_ptr() == Arc::as_ptr(resident))
    {
      clients.remove(&resident.worker_id);
    }
  }
}

impl Supervisor {
  pub(crate) fn open_client_connection(&self, connection_id: &str) {
    self
      .registry
      .clients()
      .connections
      .insert(connection_id.to_owned(), None);
  }

  pub(crate) fn bind_client(
    self: &Arc<Self>,
    connection_id: &str,
    requested: Option<String>,
  ) -> Option<String> {
    let mut clients = self.registry.clients();
    let bound = clients.connections.get_mut(connection_id)?;
    let client = requested.unwrap_or_else(|| bound.as_deref().unwrap_or(connection_id).to_owned());
    if bound.as_ref() != Some(&client) {
      if let Some(previous) = bound.replace(client.clone()) {
        clients.release(self, &previous);
      }
      for worker in clients
        .workers
        .values_mut()
        .filter(|worker| worker.owner == client)
      {
        worker.cancel();
      }
    }
    Some(client)
  }

  pub(crate) fn close_client_connection(self: &Arc<Self>, connection_id: &str) {
    let mut clients = self.registry.clients();
    if let Some(owner) = clients.connections.remove(connection_id).flatten() {
      clients.release(self, &owner);
    }
  }

  pub(crate) async fn publish_worker(self: &Arc<Self>, resident: &Arc<ResidentWorker>) {
    let descriptor = resident.descriptor.lock().await;
    let mut workers = self.registry.workers.lock().await;
    let mut clients = self.registry.clients();
    clients.remove(&resident.worker_id);
    workers.insert(resident.worker_id.clone(), Arc::clone(resident));
    if let Some(owner) = &descriptor.owner_client_id {
      let mut worker = OwnedWorker {
        owner: owner.clone(),
        resident: Arc::downgrade(resident),
        cleanup: None,
      };
      if !clients.connected(owner) {
        worker.arm(self, Instant::now() + OWNED_WORKER_DISCONNECT_GRACE);
      }
      clients.workers.insert(resident.worker_id.clone(), worker);
    }
  }

  async fn expire_owned_worker(self: &Arc<Self>, resident: &Arc<ResidentWorker>) {
    let id = tokio::task::id();
    {
      let mut clients = self.registry.clients();
      let Some(worker) = clients.workers.get_mut(&resident.worker_id) else {
        return;
      };
      if worker.resident.as_ptr() != Arc::as_ptr(resident)
        || !matches!(&worker.cleanup, Some(Cleanup::Armed(timer)) if timer.id() == id)
      {
        return;
      }
      worker.cleanup = Some(Cleanup::Expired(id));
    }
    let mut descriptor = resident.descriptor.lock().await;
    let owner = {
      let mut clients = self.registry.clients();
      let Some(worker) = clients.workers.get_mut(&resident.worker_id) else {
        return;
      };
      if !matches!(worker.cleanup, Some(Cleanup::Expired(task)) if task == id)
        || descriptor.owner_client_id.as_ref() != Some(&worker.owner)
        || self.is_stopping(resident)
      {
        return;
      }
      worker.cleanup = None;
      worker.owner.clone()
    };
    let result = Self::commit_stop_tombstone(
      resident,
      &mut descriptor,
      crate::supervisor::stop_cleanup::StopIntent::PreserveArchive,
    );
    drop(descriptor);
    if let Err(error) = result {
      self.log_line(&format!(
        "could not clean up client-owned worker {}: {error:#}",
        resident.worker_id
      ));
      return;
    }
    self.finish_committed_shutdown(resident).await;
    self.log_line(&format!(
      "stopped client-owned worker {} after its owner {owner} disconnected",
      resident.worker_id
    ));
  }
}
