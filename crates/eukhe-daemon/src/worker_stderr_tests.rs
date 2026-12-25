use super::*;
use anyhow::anyhow;

fn write_log(dir: &Path, name: &str, contents: &str) -> PathBuf {
  let path = dir.join(name);
  // The name may carry a subpath (the truncation test writes into
  // <agent>/logs/): the parent is created, not just the base dir.
  std::fs::create_dir_all(path.parent().expect("log path parent")).expect("create log dir");
  std::fs::write(&path, contents).expect("write log");
  path
}

/// Set the file's mtime to the Unix epoch plus `seconds`, so prune
/// order is deterministic regardless of filesystem timestamp
/// granularity (the `session_archive` test convention).
fn backdate(path: &Path, seconds: i64) {
  let mtime = filetime::FileTime::from_unix_time(seconds, 0);
  filetime::set_file_mtime(path, mtime).expect("set mtime");
}

#[test]
fn tail_reads_the_last_4k_from_a_line_boundary() {
  use std::fmt::Write as _;
  let dir = tempfile::tempdir().expect("temp dir");
  // 8 KiB of numbered lines: the tail must be exactly the last
  // TAIL_BYTES worth, minus the leading partial line.
  let mut contents = String::new();
  let mut line_index = 0;
  while contents.len() < 8192 {
    writeln!(contents, "panic trace line {line_index}").expect("write to String");
    line_index += 1;
  }
  let path = write_log(dir.path(), "worker-a.stderr.log", &contents);
  let tail = read_tail(&path)
    .expect("read tail")
    .expect("non-empty tail");
  assert!(tail.len() <= TAIL_BYTES as usize);
  assert!(
    tail.contains(&format!("panic trace line {}", line_index - 1)),
    "holds the newest line"
  );
  // The dropped leading partial line left the tail on a line
  // boundary: every retained line is whole.
  assert!(
    tail
      .lines()
      .all(|line| line.starts_with("panic trace line")),
    "no partial line: {tail}"
  );
  assert!(tail.starts_with("panic trace line"));
}

#[test]
fn tail_is_none_for_missing_and_empty_logs() {
  let dir = tempfile::tempdir().expect("temp dir");
  assert!(matches!(
    read_tail(&dir.path().join("absent.stderr.log")),
    Ok(None)
  ));
  let path = write_log(dir.path(), "worker-a.stderr.log", "");
  assert!(matches!(read_tail(&path), Ok(None)));
}

#[test]
fn spawn_open_truncates_a_leftover_log() {
  let dir = tempfile::tempdir().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let path = write_log(
    &agent_dir,
    "logs/worker-a.stderr.log",
    "previous launch panic\n",
  );
  assert_eq!(path, log_path(&agent_dir, "a"));
  let file = open_for_spawn(&path).expect("open for spawn");
  drop(file);
  assert_eq!(
    std::fs::read_to_string(&path).expect("reopen log"),
    "",
    "a new launch starts with an empty log"
  );
}

#[test]
fn not_ready_error_carries_the_tail() {
  let dir = tempfile::tempdir().expect("temp dir");
  let path = write_log(
    dir.path(),
    "worker-a.stderr.log",
    "Error: bind worker socket failed\nthread 'main' panicked\n",
  );
  let error = not_ready_with_tail(anyhow!("session worker a did not come up in time"), &path);
  let message = format!("{error:#}");
  assert!(
    message.starts_with("session worker a did not come up in time"),
    "headline stays first: {message}"
  );
  assert!(
    message.contains(&format!("session worker stderr ({}):", path.display())),
    "names the captured log: {message}"
  );
  assert!(
    message.contains("  Error: bind worker socket failed"),
    "indents the worker's stderr lines: {message}"
  );
  assert!(message.contains("  thread 'main' panicked"));
}

#[test]
fn not_ready_error_keeps_the_bare_headline_for_a_silent_worker() {
  let dir = tempfile::tempdir().expect("temp dir");
  let path = write_log(dir.path(), "worker-a.stderr.log", "");
  let error = not_ready_with_tail(anyhow!("session worker a did not come up in time"), &path);
  assert_eq!(
    format!("{error:#}"),
    "session worker a did not come up in time"
  );
}

#[test]
fn prune_keeps_the_newest_retained_logs() {
  let dir = tempfile::tempdir().expect("temp dir");
  let logs_dir = dir.path().join("logs");
  // One file per second of age: RETAINED_FILES plus a few excess.
  for index in 0..(RETAINED_FILES + 6) {
    let path = write_log(
      &logs_dir,
      &format!("worker-{index:03}.stderr.log"),
      "worker died\n",
    );
    backdate(&path, index as i64);
  }
  // A foreign file in the logs dir is never pruned (the daemon's
  // own log lives here too).
  let daemon_log = write_log(&logs_dir, "daemon.sock.abcd1234.log", "supervisor line\n");
  let keep = logs_dir.join("worker-000.stderr.log");
  prune_retained(&logs_dir, &keep, worker_stderr_log_name);
  let mut remaining: Vec<String> = std::fs::read_dir(&logs_dir)
    .expect("read logs dir")
    .filter_map(std::result::Result::ok)
    .map(|entry| entry.file_name().to_string_lossy().to_string())
    .collect();
  remaining.sort();
  assert_eq!(remaining.len(), RETAINED_FILES + 1);
  assert!(
    remaining.contains(&"daemon.sock.abcd1234.log".to_string()),
    "the supervisor's own log is not a prune target"
  );
  let worker_logs: Vec<&String> = remaining
    .iter()
    .filter(|name| name.starts_with("worker-"))
    .collect();
  assert_eq!(worker_logs.len(), RETAINED_FILES);
  assert!(
    remaining.contains(&"worker-000.stderr.log".to_string()),
    "the just-opened log survives even when it sorts into the deletion window"
  );
  assert!(
    worker_logs.iter().all(|name| {
      let index: i64 = name
        .trim_start_matches("worker-")
        .trim_end_matches(".stderr.log")
        .parse()
        .expect("numbered log");
      index == 0 || index >= 7
    }),
    "the oldest logs (past the spared keep) were the ones pruned: {remaining:?}"
  );
  assert_eq!(
    std::fs::read_to_string(&daemon_log).expect("daemon log readable"),
    "supervisor line\n",
    "foreign logs are only listed, never rewritten"
  );
}

#[test]
fn socket_log_retention_keeps_the_newest_and_spares_foreign_logs() {
  let dir = tempfile::tempdir().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let logs_dir = agent_dir.join("logs");
  std::fs::create_dir_all(&logs_dir).expect("logs dir");
  for index in 0..(RETAINED_FILES + 6) {
    let path = write_log(&logs_dir, &format!("one.sock.{index:08x}.log"), "line\n");
    backdate(&path, index as i64);
  }
  let rotated = write_log(&logs_dir, "other.sock.abcdef01.log.1", "line\n");
  backdate(&rotated, 0);
  let fresh = write_log(&logs_dir, "fresh.sock.abcdef01.log", "line\n");
  let socket = dir.path().join("daemon.sock");
  let keep = crate::paths::daemon_log_path(&socket, &agent_dir);
  std::fs::write(&keep, "supervisor started\n").expect("keep log");
  let foreign = write_log(&logs_dir, "worker-009.stderr.log", "worker\n");
  let jsonl = write_log(&logs_dir, "agent.jsonl", "{}\n");

  assert_eq!(
    prune_socket_logs(&agent_dir, &socket),
    7,
    "the oldest socket logs past the cap are pruned, the rotation included"
  );
  let remaining_socket_logs = std::fs::read_dir(&logs_dir)
    .expect("read logs dir")
    .filter_map(std::result::Result::ok)
    .filter(|entry| socket_log_name(&entry.file_name().to_string_lossy()))
    .count();
  assert_eq!(
    remaining_socket_logs,
    RETAINED_FILES + 2,
    "the newest RETAINED_FILES aged logs plus the fresh log and the keep survive"
  );
  assert!(keep.exists());
  assert!(fresh.exists());
  assert!(foreign.exists());
  assert!(jsonl.exists());
}

#[test]
fn prune_spares_a_fresh_burst_of_launches() {
  let dir = tempfile::tempdir().expect("temp dir");
  let logs_dir = dir.path().join("logs");
  for index in 0..(RETAINED_FILES + 6) {
    write_log(
      &logs_dir,
      &format!("worker-{index:03}.stderr.log"),
      "worker died\n",
    );
  }
  prune_retained(&logs_dir, Path::new("absent-keep"), worker_stderr_log_name);
  let fresh = std::fs::read_dir(&logs_dir).expect("read logs dir").count();
  assert_eq!(fresh, RETAINED_FILES + 6, "a fresh burst is not pruned");
  // The burst ages past the window: the same prune collapses it to
  // the retention cap.
  for index in 0..(RETAINED_FILES + 6) {
    backdate(&logs_dir.join(format!("worker-{index:03}.stderr.log")), 0);
  }
  prune_retained(&logs_dir, Path::new("absent-keep"), worker_stderr_log_name);
  let aged = std::fs::read_dir(&logs_dir).expect("read logs dir").count();
  assert_eq!(aged, RETAINED_FILES, "an aged burst collapses to the cap");
}
