use super::*;

#[test]
fn verified_force_kill_reports_confirmed_death_and_removes_the_socket() {
  let tmp = tempfile::tempdir().expect("tempdir");
  let socket_path = tmp.path().join("daemon.sock");
  std::fs::write(&socket_path, b"").expect("create the socket file");
  let mut child = std::process::Command::new("sleep")
    .arg("60")
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .spawn()
    .expect("spawn a sleep child");
  let pid = child.id();
  let mut handled_pids = std::collections::HashSet::new();

  let outcome = verified_force_kill(
    pid,
    &socket_path,
    "killed unreachable background service".to_string(),
    &mut handled_pids,
  );

  match outcome {
    StopOutcome::Reaped(action) => {
      assert_eq!(action, "killed unreachable background service");
    }
    StopOutcome::Skipped(reason) => panic!("expected a reaped outcome, got {reason}"),
  }
  // Only the confirmed death joins the handled set and unlinks the
  // socket (the contract this helper enforces).
  assert!(handled_pids.contains(&pid));
  assert!(
    !socket_path.exists(),
    "a confirmed death removes the socket file"
  );
  let _ = child.wait();
}

#[test]
fn shutdown_report_json_pins_the_failure_shape() {
  let mut outcomes = StopReport::default();
  outcomes.record(
    Path::new("/tmp/r6-shape.sock"),
    StopOutcome::Skipped(
      "could not safely stop daemon (pid 4242); it survived SIGKILL".to_string(),
    ),
  );
  let report = serde_json::from_str::<serde_json::Value>(
    &crate::json_out::json_document(&outcomes.shutdown_report()).expect("the report serializes"),
  )
  .expect("well-formed JSON");
  assert_eq!(
    report,
    serde_json::json!({
        "stopped": [],
        "failed": [
            {
                "socketPath": "/tmp/r6-shape.sock",
                "reason": "could not safely stop daemon (pid 4242); it survived SIGKILL"
            }
        ]
    })
  );
}
