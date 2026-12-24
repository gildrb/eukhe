use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::backpressure::RouteAdmission;
use crate::registry::ResidentWorker;
use crate::supervisor::Supervisor;
use crate::timeouts;
use eukhe_types::daemon::{DaemonWorkerDescriptor, StopOutcome};

const CHILD_CLOSE_RETRY_ATTEMPTS: u32 = 3;
const CHILD_CLOSE_RETRY_DELAY_MS: u64 = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChildClose {
  Closed,
  Signaled,
  Open,
}

impl Supervisor {
  pub(crate) async fn close_children_of_dead_parent(
    self: &Arc<Self>,
    parent: &Arc<ResidentWorker>,
  ) {
    let children = self.resident_children_of_worker(parent).await;
    self
      .close_orphaned_children(
        &format!("session worker {} died", parent.worker_id),
        children,
      )
      .await;
  }

  pub(crate) async fn close_children_of_headless_parent(self: &Arc<Self>, parent_id: &str) {
    let children = self.resident_children_of(parent_id).await;
    self
      .close_orphaned_children(&format!("headless parent {parent_id} left"), children)
      .await;
  }

  async fn close_orphaned_children(
    self: &Arc<Self>,
    why: &str,
    children: Vec<Arc<ResidentWorker>>,
  ) {
    if children.is_empty() {
      return;
    }
    self.log_line(&format!(
      "{why} with {} resident RLM child(ren); closing them with the parent",
      children.len()
    ));
    let mut round = children;
    let mut unclosed = Vec::new();
    while !round.is_empty() {
      let closes =
        futures::future::join_all(round.iter().map(|child| self.close_dead_child(child))).await;
      let mut orphaned = Vec::new();
      for (child, close) in round.into_iter().zip(closes) {
        match close {
          ChildClose::Closed => {}
          ChildClose::Signaled => {
            orphaned.extend(self.resident_children_of_worker(&child).await);
          }
          ChildClose::Open => unclosed.push(child),
        }
      }
      round = orphaned;
    }
    if !unclosed.is_empty() {
      let supervisor = Arc::clone(self);
      tokio::spawn(async move {
        supervisor.retry_close_children(unclosed).await;
      });
    }
  }

  async fn retry_close_children(self: Arc<Self>, children: Vec<Arc<ResidentWorker>>) {
    let mut unclosed = children;
    for _ in 0..CHILD_CLOSE_RETRY_ATTEMPTS {
      tokio::time::sleep(Duration::from_millis(CHILD_CLOSE_RETRY_DELAY_MS)).await;
      if self.is_shutting_down() {
        return;
      }
      let mut still_open = Vec::new();
      for child in unclosed {
        if self.child_is_gone(&child).await {
          self.log_line(&format!(
            "RLM child worker {} is gone; its parent-death close ends",
            child.worker_id
          ));
          continue;
        }
        match self.close_dead_child(&child).await {
          ChildClose::Closed => {}
          ChildClose::Signaled => {
            still_open.extend(self.resident_children_of_worker(&child).await);
          }
          ChildClose::Open => still_open.push(child),
        }
      }
      unclosed = still_open;
      if unclosed.is_empty() {
        return;
      }
    }
    for child in &unclosed {
      self.log_line(&format!(
        "RLM child worker {} outlived its dead parent and could not be closed",
        child.worker_id
      ));
    }
  }

  async fn child_is_gone(&self, child: &Arc<ResidentWorker>) -> bool {
    let resident = self
      .registry
      .get(&child.worker_id)
      .await
      .is_some_and(|current| Arc::ptr_eq(&current, child));
    let pid = child.descriptor.lock().await.pid;
    let exited = u32::try_from(pid)
      .ok()
      .filter(|pid| *pid != 0)
      .is_some_and(|pid| matches!(crate::lease::is_process_alive(pid), Ok(false)));
    !resident || exited
  }

  async fn close_dead_child(self: &Arc<Self>, child: &Arc<ResidentWorker>) -> ChildClose {
    match self
      .route_command_typed(
        child,
        "kill",
        json!({ "rlmCloseReason": "shutdown" }),
        timeouts::derived().stop_grace_ms,
        RouteAdmission::Control,
      )
      .await
    {
      Ok(response) if response.success => {
        child
          .intentional_stop
          .store(true, std::sync::atomic::Ordering::SeqCst);
        let stopped = self.stop_worker(child).await;
        if let Err(error) = &stopped {
          self.log_line(&format!(
                        "parent-death stop of RLM child worker {} failed: {error:#}; the retry walk keeps the child",
                        child.worker_id
                    ));
        }
        close_outcome_after_stop(&stopped)
      }
      Ok(response) => {
        self.log_line(&format!(
          "parent-death close of RLM child worker {} failed: {}",
          child.worker_id,
          response
            .error
            .unwrap_or_else(|| "worker refused the close".to_string())
        ));
        ChildClose::Open
      }
      Err(error) => {
        self.log_line(&format!(
          "parent-death close of RLM child worker {} failed: {error:#}; stopping its process",
          child.worker_id
        ));
        self.stop_unanswered_child(child).await
      }
    }
  }

  async fn stop_unanswered_child(self: &Arc<Self>, child: &Arc<ResidentWorker>) -> ChildClose {
    match self.stop_unanswering_worker(child).await {
      Ok(outcome) => {
        match outcome {
                    StopOutcome::Settled | StopOutcome::ForcedEffectsUnknown => {}
                    StopOutcome::Survived => self.log_line(&format!(
                        "RLM child worker {} survived its parent-death stop; its tombstoned descriptor carries the stop to the next boot",
                        child.worker_id
                    )),
                }
        ChildClose::Signaled
      }
      Err(error) => {
        self.log_line(&format!(
          "parent-death stop of RLM child worker {} failed: {error:#}",
          child.worker_id
        ));
        ChildClose::Open
      }
    }
  }

  async fn resident_children_of_worker(
    &self,
    parent: &Arc<ResidentWorker>,
  ) -> Vec<Arc<ResidentWorker>> {
    let parent_id = parent
      .descriptor
      .lock()
      .await
      .root_active_session_id
      .clone();
    let mut children = self.resident_children_of(&parent_id).await;
    children.retain(|child| child.worker_id != parent.worker_id);
    children
  }

  async fn resident_children_of(&self, parent_id: &str) -> Vec<Arc<ResidentWorker>> {
    let mut children = Vec::new();
    for resident in self.registry.list().await {
      let descriptor = resident.descriptor.lock().await;
      if child_names_parent(&descriptor, parent_id) {
        drop(descriptor);
        children.push(resident);
      }
    }
    children
  }
}

fn close_outcome_after_stop(stop_result: &anyhow::Result<StopOutcome>) -> ChildClose {
  match stop_result {
    Ok(_) => ChildClose::Closed,
    Err(_) => ChildClose::Open,
  }
}

fn child_names_parent(descriptor: &DaemonWorkerDescriptor, parent_id: &str) -> bool {
  descriptor
    .create_command
    .rest
    .get("runtimeMetadata")
    .and_then(|metadata| metadata.get("parentActiveSessionId"))
    .and_then(Value::as_str)
    .is_some_and(|candidate| candidate == parent_id)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn descriptor(runtime_metadata: Option<Value>) -> DaemonWorkerDescriptor {
    let mut create_command = json!({
        "sessionPath": "/tmp/child.jsonl",
        "noSession": false,
        "cwd": "/work",
    });
    if let Some(metadata) = runtime_metadata {
      create_command["runtimeMetadata"] = metadata;
    }
    serde_json::from_value(json!({
        "version": 2,
        "workerId": "w-child",
        "pid": 42,
        "socketPath": "/tmp/w.sock",
        "recoveryJournalPath": "/tmp/w.recovery.jsonl",
        "supervisorSocketPath": "/tmp/s.sock",
        "authenticationToken": "token",
        "rootActiveSessionId": "child-root",
        "createdAt": "t",
        "updatedAt": "t",
        "lifecycle": "starting",
        "consecutiveFailures": 0,
        "createCommand": create_command,
    }))
    .expect("descriptor json")
  }

  #[test]
  fn a_subagent_names_its_parent_by_active_session_id() {
    let metadata = json!({
        "kind": "subagent",
        "rlmChildId": "sub-1",
        "parentActiveSessionId": "parent-root",
        "rlmDepth": 1,
    });
    let child = descriptor(Some(metadata));
    assert!(child_names_parent(&child, "parent-root"));
    assert!(!child_names_parent(&child, "another-root"));
  }

  #[test]
  fn a_top_level_session_never_matches_a_parent() {
    assert!(!child_names_parent(&descriptor(None), "parent-root"));
    let root = descriptor(Some(json!({ "kind": "root" })));
    assert!(!child_names_parent(&root, "parent-root"));
  }

  #[test]
  fn a_failed_stop_keeps_the_child_open_for_retry() {
    assert_eq!(
      close_outcome_after_stop(&Ok(StopOutcome::Settled)),
      ChildClose::Closed
    );
    assert_eq!(
      close_outcome_after_stop(&Err(anyhow::anyhow!("tombstone write failed"))),
      ChildClose::Open
    );
  }
}
