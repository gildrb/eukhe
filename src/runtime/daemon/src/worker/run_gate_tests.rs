use std::sync::{Arc, Mutex};

use eukhe_durable::types::SubmissionId;
use serde_json::json;

use super::{lock_core, AdmissionState, Quiesced, RunAdmission};
use crate::hosting::work_gate::{QuiesceAnswer, Work};
use crate::journal::WorkerRecoveryJournal;
use crate::protocol::{response_failure, response_success};
use crate::worker::{SessionCore, Worker, WorkerConfig};

/// A run start waits at a quiesced gate and goes on once it opens.
#[tokio::test]
async fn a_run_start_waits_at_a_quiesced_gate_until_it_opens() {
  let core = Arc::new(Mutex::new(SessionCore::test_core("/".to_string())));
  assert_eq!(
    lock_core(&core).run_gate.gate.quiesce(Work::Idle),
    QuiesceAnswer::Quiesced
  );
  assert_eq!(RunAdmission::try_enter(&core).err(), Some(Quiesced));
  let waiting = RunAdmission::enter(&core);
  tokio::pin!(waiting);
  assert!(futures::poll!(&mut waiting).is_pending());
  lock_core(&core).run_gate.open();
  let admission = waiting.await;
  assert!(lock_core(&core).run_gate.admitted());
  assert!(matches!(
    &lock_core(&core).run_gate.admission,
    AdmissionState::Exclusive { .. }
  ));
  drop(admission);
  assert!(!lock_core(&core).run_gate.admitted());
  assert!(matches!(
    &lock_core(&core).run_gate.admission,
    AdmissionState::None
  ));
}

#[test]
fn a_new_admission_or_reset_invalidates_child_placement() -> Result<(), Quiesced> {
  let core = Arc::new(Mutex::new(SessionCore::test_core(String::new())));
  lock_core(&core).runtime_kind = crate::worker::RuntimeKind::Subagent;
  let id = SubmissionId::from_number(1);
  let prompt = RunAdmission::try_enter(&core)?;
  prompt.record_child_submission(id);
  assert_eq!(lock_core(&core).run_gate.child_submission(), Some(id));
  drop(prompt);
  assert_eq!(lock_core(&core).run_gate.child_submission(), Some(id));
  assert!(matches!(
    &lock_core(&core).run_gate.admission,
    AdmissionState::Retained { .. }
  ));

  let next = RunAdmission::try_enter(&core)?;
  assert_eq!(lock_core(&core).run_gate.child_submission(), None);
  assert!(matches!(
    &lock_core(&core).run_gate.admission,
    AdmissionState::Exclusive { .. }
  ));
  lock_core(&core).run_gate.clear_child_submission();
  assert!(matches!(
    &lock_core(&core).run_gate.admission,
    AdmissionState::Shared { .. }
  ));
  next.record_child_submission(SubmissionId::from_number(2));
  drop(next);
  assert_eq!(lock_core(&core).run_gate.child_submission(), None);
  assert!(matches!(
    &lock_core(&core).run_gate.admission,
    AdmissionState::None
  ));
  Ok(())
}

#[test]
fn clearing_a_retained_child_submission_forgets_it() -> Result<(), Quiesced> {
  let core = Arc::new(Mutex::new(SessionCore::test_core(String::new())));
  lock_core(&core).runtime_kind = crate::worker::RuntimeKind::Subagent;
  let prompt = RunAdmission::try_enter(&core)?;
  prompt.record_child_submission(SubmissionId::from_number(1));
  drop(prompt);
  lock_core(&core).run_gate.clear_child_submission();
  assert_eq!(lock_core(&core).run_gate.child_submission(), None);
  assert!(matches!(
    &lock_core(&core).run_gate.admission,
    AdmissionState::None
  ));
  Ok(())
}

#[test]
fn neither_overlapping_admission_can_publish_after_the_other_drops() -> Result<(), Quiesced> {
  let core = Arc::new(Mutex::new(SessionCore::test_core(String::new())));
  lock_core(&core).runtime_kind = crate::worker::RuntimeKind::Subagent;
  for first_drops in [true, false] {
    let first = RunAdmission::try_enter(&core)?;
    let second = RunAdmission::try_enter(&core)?;
    assert!(matches!(
      &lock_core(&core).run_gate.admission,
      AdmissionState::Shared { .. }
    ));
    let (finished, remaining) = if first_drops {
      (first, second)
    } else {
      (second, first)
    };
    drop(finished);
    assert!(matches!(
      &lock_core(&core).run_gate.admission,
      AdmissionState::Shared { .. }
    ));
    remaining.record_child_submission(SubmissionId::from_number(1));
    drop(remaining);
    assert_eq!(lock_core(&core).run_gate.child_submission(), None);
    assert!(matches!(
      &lock_core(&core).run_gate.admission,
      AdmissionState::None
    ));
  }
  Ok(())
}

/// A worker before its `create`: no session is open yet.
fn uncreated_worker(dir: &std::path::Path) -> Worker {
  std::fs::create_dir_all(dir.join("agent")).expect("agent dir");
  std::fs::create_dir_all(dir.join("work")).expect("cwd");
  let worker = Worker::new(
    WorkerConfig {
      socket_path: dir.join("worker.sock"),
      supervisor_socket_path: std::path::PathBuf::new(),
      token: "token".to_owned(),
      worker_instance_id: String::new(),
      active_session_id: "worker-test".to_owned(),
      agent_dir: dir.join("agent"),
      recovery_journal_path: dir.join("recovery.jsonl"),
      script: Some(json!({ "responses": [] })),
    },
    None,
  );
  *worker.recovery.lock().unwrap() =
    Some(WorkerRecoveryJournal::open(&dir.join("recovery.jsonl")).expect("journal"));
  worker
}

/// A created worker on an in-memory session (no model call runs).
async fn created_worker(dir: &std::path::Path) -> Arc<Worker> {
  let worker = uncreated_worker(dir);
  let created = worker
    .dispatch(
      "create",
      &json!({ "noSession": true, "cwd": dir.join("work") }),
    )
    .await;
  assert!(created.success, "create failed: {created:?}");
  Arc::new(worker)
}

/// A worker still initializing reports no work: it quiesces, and its
/// closed gate holds back the run its create could start.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_still_initializing_quiesces() {
  let dir = tempfile::tempdir().expect("tempdir");
  let worker = uncreated_worker(dir.path());
  assert_eq!(
    worker.dispatch("worker_quiesce", &json!({})).await,
    response_success(None, "worker_quiesce", None)
  );
  assert_eq!(RunAdmission::try_enter(&worker.core).err(), Some(Quiesced));
}

/// A run start that passed the gate makes a quiesce busy (its input
/// may not be visible yet); an idle worker quiesces, refuses new run
/// starts, and admits them again after the release.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_quiesce_is_busy_while_a_run_start_is_admitted() {
  let dir = tempfile::tempdir().expect("tempdir");
  let worker = created_worker(dir.path()).await;
  let admitted = RunAdmission::try_enter(&worker.core).expect("an open gate");
  assert_eq!(
    worker.dispatch("worker_quiesce", &json!({})).await,
    response_failure(None, "worker_quiesce", "Session has work in flight", None)
  );
  drop(admitted);
  assert_eq!(
    worker.dispatch("worker_quiesce", &json!({})).await,
    response_success(None, "worker_quiesce", None)
  );
  assert_eq!(RunAdmission::try_enter(&worker.core).err(), Some(Quiesced));
  assert_eq!(
    worker.dispatch("worker_release", &json!({})).await,
    response_success(None, "worker_release", None)
  );
  assert!(RunAdmission::try_enter(&worker.core).is_ok());
}
