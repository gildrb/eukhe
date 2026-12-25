use super::*;
use crate::descriptor::persist_worker;

fn supervisor_in(dir: &Path) -> Arc<Supervisor> {
  let agent_dir = dir.join("agent");
  std::fs::create_dir_all(&agent_dir).unwrap();
  Arc::new(
    Supervisor::new(crate::supervisor::SupervisorOptions {
      socket_path: dir.join("daemon.sock"),
      agent_dir,
    })
    .expect("supervisor"),
  )
}

fn reaped_pid() -> u32 {
  let mut child = std::process::Command::new("true")
    .spawn()
    .expect("spawn true");
  let pid = child.id();
  let _ = child.wait();
  pid
}

#[test]
fn recovery_journal_retirement_requires_positive_owner_death_evidence() {
  for (alive, expected, current, gone) in [
    (Some(false), None, None, true),
    (Some(true), Some("old"), Some("new"), true),
    (Some(true), Some("same"), Some("same"), false),
    (Some(true), None, Some("current"), false),
    (Some(true), Some("expected"), None, false),
    (Some(true), None, None, false),
    (None, Some("old"), Some("new"), false),
    (None, None, None, false),
  ] {
    assert_eq!(
      recovery_journal_owner_is_gone(alive, expected, current),
      gone,
      "liveness={alive:?}, expected={expected:?}, current={current:?}"
    );
  }
}

#[tokio::test]
async fn the_provably_gone_retire_removes_the_recovery_journal() {
  let dir = tempfile::tempdir().expect("temp dir");
  let supervisor = supervisor_in(dir.path());
  let descriptor_dir = supervisor.descriptor_dir.clone();
  std::fs::create_dir_all(&descriptor_dir).expect("descriptor dir");
  let pid = reaped_pid();
  let journal_path = descriptor_dir.join("w-gone.recovery.jsonl");
  std::fs::write(&journal_path, "{}\n").expect("journal");
  let unowned_journal = descriptor_dir.join("w-unowned.recovery.jsonl");
  let unknown_journal = descriptor_dir.join("w-unknown.recovery.jsonl");
  let retained = b"{\"queued\":\"durable work\"}\n";
  std::fs::write(&unowned_journal, retained).expect("unowned journal");
  std::fs::write(&unknown_journal, retained).expect("unknown journal");
  std::fs::write(descriptor_dir.join("w-unknown.json"), "not json")
    .expect("unverifiable descriptor");
  let descriptor: DaemonWorkerDescriptor = serde_json::from_value(json!({
      "version": 2,
      "workerId": "w-gone",
      "pid": pid,
      "socketPath": "/tmp/w-gone.sock",
      "recoveryJournalPath": journal_path.to_string_lossy(),
      "supervisorSocketPath": supervisor.options.socket_path.to_string_lossy(),
      "authenticationToken": "token",
      "rootActiveSessionId": "w-gone",
      "createdAt": "2026-10-07T00:00:00Z",
      "updatedAt": "2026-10-07T00:00:00Z",
      "lifecycle": "ready",
      "createCommand": {},
      "consecutiveFailures": 0,
  }))
  .expect("descriptor");
  let descriptor_path = descriptor_dir.join("w-gone.json");
  persist_worker(&descriptor_path, &descriptor).expect("descriptor persisted");
  let resident = ResidentWorker::new("w-gone".to_string(), descriptor, descriptor_path.clone());

  supervisor.retire_worker_after_stop(&resident).await;

  assert!(
    !journal_path.exists(),
    "the journal dies with the descriptor"
  );
  assert!(!descriptor_path.exists());
  assert_eq!(std::fs::read(unowned_journal).unwrap(), retained);
  assert_eq!(std::fs::read(unknown_journal).unwrap(), retained);
}

/// ADR 0011's kill boundary on a wedged worker: its stop route never
/// answers (a run wedged in the close) and its process ignores SIGTERM.
/// The stop asks within the stop grace, then kills the whole process
/// group — the worker and the grandchild its run started — and records
/// the stop as effects-unknown. (The old stop waited out the 30 s route
/// budget and signalled the leader alone.)
// Linux-only: the kill rides a pidfd and the /proc descendant-group
// census; elsewhere the daemon never signals an unverifiable process.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_wedged_worker_is_killed_with_its_group_after_the_grace() {
  use std::io::BufRead as _;

  let dir = tempfile::tempdir().expect("temp dir");
  let supervisor = supervisor_in(dir.path());
  let descriptor_dir = supervisor.descriptor_dir.clone();
  std::fs::create_dir_all(&descriptor_dir).expect("descriptor dir");
  let mut command = std::process::Command::new("sh");
  command
    // A grandchild in the worker's group, and one leading a group of
    // its own (the kernel's / a `bash()` job's shape).
    .args([
      "-c",
      "trap '' TERM; sleep 60 & echo $!; setsid sleep 60 & echo $!; wait",
    ])
    .stdout(std::process::Stdio::piped());
  eukhe_core::platform::process::set_new_process_group(&mut command);
  let mut worker = command.spawn().expect("spawn the wedged stand-in");
  let pid = worker.id();
  let mut stdout = std::io::BufReader::new(worker.stdout.take().expect("stdout"));
  let mut read_pid = || {
    let mut line = String::new();
    stdout.read_line(&mut line).expect("a descendant pid");
    line.trim().parse::<u32>().expect("a pid")
  };
  let grandchild = read_pid();
  let own_group = read_pid();
  // Readiness: the separate group exists before the stop runs.
  while eukhe_core::platform::process::process_group_id(own_group) != i32::try_from(own_group).ok()
  {
    tokio::time::sleep(Duration::from_millis(5)).await;
  }
  let descriptor: DaemonWorkerDescriptor = serde_json::from_value(json!({
      "version": 2,
      "workerId": "w-wedged",
      "pid": pid,
      "processStartId": crate::lease::get_process_start_id(pid),
      "socketPath": dir.path().join("w-wedged.sock").to_string_lossy(),
      "recoveryJournalPath": descriptor_dir.join("w-wedged.recovery.jsonl").to_string_lossy(),
      "supervisorSocketPath": supervisor.options.socket_path.to_string_lossy(),
      "authenticationToken": "token",
      "rootActiveSessionId": "w-wedged",
      "createdAt": "2026-10-13T00:00:00Z",
      "updatedAt": "2026-10-13T00:00:00Z",
      "lifecycle": "ready",
      "createCommand": {},
      "consecutiveFailures": 0,
  }))
  .expect("descriptor");
  let resident = ResidentWorker::new(
    "w-wedged".to_string(),
    descriptor,
    descriptor_dir.join("w-wedged.json"),
  );
  // A live command channel nobody answers: the wedged worker.
  let (cmd_tx, _cmd_rx) = tokio::sync::mpsc::channel(8);
  *resident.cmd_tx.lock().await = Some(cmd_tx);

  let started = std::time::Instant::now();
  let outcome = supervisor.shut_down_within_grace(&resident).await;
  let elapsed = started.elapsed();

  assert_eq!(outcome, StopOutcome::ForcedEffectsUnknown);
  // The grace, the SIGTERM grace, and slack for the kill itself.
  assert!(
    elapsed < Duration::from_millis(timeouts::derived().stop_grace_ms) + Duration::from_secs(5),
    "the stop outlived its grace: {elapsed:?}"
  );
  assert!(!crate::lease::is_process_alive(pid).unwrap_or(true));
  let deadline = std::time::Instant::now() + Duration::from_secs(5);
  for descendant in [grandchild, own_group] {
    while crate::lease::is_process_alive(descendant).unwrap_or(true) {
      assert!(
        std::time::Instant::now() < deadline,
        "descendant {descendant} survived the stop"
      );
      tokio::time::sleep(Duration::from_millis(10)).await;
    }
  }
  let _ = worker.wait();
}
