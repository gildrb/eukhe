use super::*;

#[tokio::test]
async fn shell_runner_runs_gates_and_snapshots() {
  let dir = tempfile::TempDir::new().unwrap();
  let runner = ShellGateRunner::new(dir.path());
  let passing = runner.run_gate("exit 0", 5_000).await.unwrap();
  assert_eq!(passing.status, Some(0));
  let failing = runner
    .run_gate("echo boom >&2; exit 3", 5_000)
    .await
    .unwrap();
  assert_eq!(failing.status, Some(3));
  assert_eq!(failing.stderr.trim(), "boom");
  // Timeout: a sleeping gate is killed and reported as timed out.
  let timed_out = runner.run_gate("sleep 5", 50).await.unwrap();
  assert!(timed_out.timed_out);
  // Outside a git worktree no snapshot is captured.
  assert!(runner.capture_snapshot().await.is_none());
}

#[tokio::test]
async fn shell_runner_snapshot_tracks_workspace_changes() {
  let dir = tempfile::TempDir::new().unwrap();
  let run = |args: &[&str]| {
    let mut command = std::process::Command::new("git");
    command.args(args).current_dir(dir.path());
    command
      .output()
      .map(|output| {
        (
          output.status.success(),
          String::from_utf8_lossy(&output.stderr).to_string(),
        )
      })
      .unwrap()
  };
  assert!(run(&["init", "-q"]).0);
  run(&["config", "user.email", "t@example.com"]);
  run(&["config", "user.name", "t"]);
  std::fs::write(dir.path().join("tracked.txt"), "one\n").unwrap();
  std::fs::write(dir.path().join("Cargo.lock"), "old\n").unwrap();
  std::fs::write(dir.path().join(".gitignore"), "verification/scratch\n").unwrap();
  assert!(run(&["add", "."]).0);
  assert!(run(&["commit", "-q", "-m", "init"]).0);
  let runner = ShellGateRunner::new(dir.path());
  let empty = runner.capture_snapshot().await.unwrap();
  // An untracked file changes the snapshot (content-hashed).
  std::fs::write(dir.path().join("untracked.txt"), "hello\n").unwrap();
  let with_file = runner.capture_snapshot().await.unwrap();
  assert!(with_file.status.contains("?? untracked.txt"));
  assert_ne!(with_file.untracked_hash, empty.untracked_hash);
  // Same content again: an identical snapshot (the comparison basis).
  let same = runner.capture_snapshot().await.unwrap();
  assert_eq!(same, with_file);
  // A tracked modification changes the diff instead.
  std::fs::write(dir.path().join("tracked.txt"), "two\n").unwrap();
  let modified = runner.capture_snapshot().await.unwrap();
  assert!(modified.diff.contains("+two"));
  assert_ne!(modified, with_file);
  assert_eq!(
    untracked_paths_from_status(&modified.status),
    vec!["untracked.txt".to_string()]
  );
  let digest = hash_untracked_path(&dir.path().join("untracked.txt"));
  assert!(digest.starts_with("file:"));
  std::fs::write(dir.path().join("Cargo.lock"), "updated\n").unwrap();
  let checks = dir.path().join("verification");
  std::fs::create_dir(&checks).unwrap();
  std::fs::write(checks.join("scratch"), "local").unwrap();
  std::fs::write(checks.join("proof.bend"), "first").unwrap();
  let all = runner.capture_snapshot().await.unwrap();
  assert!(all.diff.contains("+updated"));
  assert!(all.status.contains("?? verification/proof.bend"));
  assert!(!all.status.contains("scratch"));
  let nested = ShellGateRunner::new(&checks);
  let first = nested.capture_snapshot().await.unwrap();
  assert!(!first.status.contains("Cargo.lock"));
  std::fs::write(checks.join("proof.bend"), "second").unwrap();
  let second = nested.capture_snapshot().await.unwrap();
  assert_ne!(first.untracked_hash, second.untracked_hash);
}
