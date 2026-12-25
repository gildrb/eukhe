use super::*;

/// This very process reads alive wherever the probe lands: /proc's
/// state line on Linux, kill(0) + the process record where /proc is
/// not mounted.
#[test]
fn a_live_process_reads_alive() {
  assert!(is_process_alive(std::process::id()).expect("liveness probe"));
}

/// A pid beyond `pid_t`'s range cannot name a process - and must not
/// wrap into kill's negative "every process" argument.
#[test]
fn a_pid_beyond_the_pidt_range_is_dead() {
  assert!(!is_process_alive(u32::MAX).expect("liveness probe"));
}

/// A pid that cannot exist has no /proc entry even on Linux, so it
/// exercises the kill(0) fallback on both probe families and reads
/// dead.
#[test]
fn a_nonexistent_pid_reads_dead_through_the_fallback() {
  assert!(!is_process_alive(100_000_000).expect("liveness probe"));
}

/// A dead pid answers `None` without spawning `ps`: the parent re-runs
/// this test with a `PATH` whose only `ps` is a fake that would turn
/// any spawn into `Some("ps:...")`.
#[test]
fn a_dead_pid_has_no_identity_and_spawns_no_ps() {
  use std::os::unix::fs::PermissionsExt;
  const CHILD: &str = "EUKHE_TYPES_DEAD_PID_PS_CHILD";
  if std::env::var_os(CHILD).is_none() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fake_ps = dir.path().join("ps");
    std::fs::write(&fake_ps, "#!/bin/sh\necho 'Thu Jan  1 00:00:00 1970'\n")
      .expect("write the fake ps");
    std::fs::set_permissions(&fake_ps, std::fs::Permissions::from_mode(0o755))
      .expect("make the fake ps executable");
    let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
      .args([
        "--exact",
        "platform::process::liveness_tests::a_dead_pid_has_no_identity_and_spawns_no_ps",
      ])
      .env(CHILD, "1")
      .env("PATH", dir.path())
      .output()
      .expect("re-run with only the fake ps on PATH");
    assert!(
      output.status.success(),
      "{}{}",
      String::from_utf8_lossy(&output.stdout),
      String::from_utf8_lossy(&output.stderr)
    );
    return;
  }
  // A spawned `ps` resolves to the fake and would answer `Some("ps:...")`.
  let ps = std::process::Command::new("ps").output().unwrap();
  assert!(
    !ps.stdout.is_empty(),
    "{}",
    String::from_utf8_lossy(&ps.stdout)
  );
  assert_eq!(process_start_id(100_000_000), None);
  assert!(process_start_id(std::process::id()).is_some());
}
