use super::*;
use serde_json::Map;

#[test]
fn write_file_atomic_replaces_an_existing_destination() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("descriptor.json");
  std::fs::write(&path, "stale").unwrap();
  write_file_atomic(&path, "next").unwrap();
  assert_eq!(std::fs::read_to_string(&path).unwrap(), "next");
  assert!(
    std::fs::read_dir(dir.path()).unwrap().count() == 1,
    "the temp file must not survive the rename"
  );
}

/// A full disk (`/dev/full` answers every write with ENOSPC) fails the
/// write with the file it was writing: the supervisor's startup error
/// names the path that ran out of space.
#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_names_the_file_it_failed_to_write() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join(SUPERVISOR_CONFIG_FILE_NAME);
  let temp = path.with_extension(format!("tmp-{}", std::process::id()));
  std::os::unix::fs::symlink("/dev/full", &temp).unwrap();
  let error = write_file_atomic_unsynced(&path, "{}").unwrap_err();
  assert_eq!(
    format!("{error:#}"),
    format!(
      "write {}: No space left on device (os error 28)",
      temp.display()
    )
  );
}

#[test]
fn unsynced_atomic_write_replaces_an_existing_destination() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("supervisor.config.json");
  std::fs::write(&path, "stale").unwrap();
  write_file_atomic_unsynced(&path, "next").unwrap();
  assert_eq!(std::fs::read_to_string(&path).unwrap(), "next");
  assert!(
    std::fs::read_dir(dir.path()).unwrap().count() == 1,
    "the temp file must not survive the unsynced rename"
  );
}

#[test]
fn persist_worker_at_unsynced_stamps_and_round_trips() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("w.json");
  let descriptor: WorkerDescriptor = serde_json::from_value(json!({
      "version": 2,
      "workerId": "wspawn",
      "pid": 4242,
      "socketPath": "/tmp/w.sock",
      "recoveryJournalPath": "/tmp/w.recovery.jsonl",
      "supervisorSocketPath": "/tmp/d.sock",
      "authenticationToken": "tok",
      "rootActiveSessionId": "wspawn",
      "createdAt": "2026-10-01T00:00:00Z",
      "updatedAt": "2026-10-01T00:00:00Z",
      "lifecycle": "starting",
      "createCommand": {},
      "consecutiveFailures": 0,
  }))
  .expect("descriptor");
  persist_worker_at(&path, &descriptor, TempSync::Unsynced).expect("persist");
  let persisted: WorkerDescriptor =
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).expect("parse");
  // The spawn record carries the same content the durable persist
  // would (the stamp included) — only the pre-rename fsync differs.
  assert_eq!(persisted.worker_id, "wspawn");
  assert_eq!(persisted.pid, 4242);
  assert_eq!(persisted.lifecycle, WorkerLifecycle::Starting);
  assert_ne!(
    persisted.updated_at, descriptor.updated_at,
    "the fresh updated_at stamp rides the spawn record"
  );
  assert!(
    std::fs::read_dir(dir.path()).unwrap().count() == 1,
    "the temp file must not survive the rename"
  );
}

#[test]
fn persisted_supervisor_config_round_trips_through_the_unsynced_write() {
  let dir = tempfile::tempdir().unwrap();
  let socket = dir.path().join("d.sock");
  let path = dir.path().join("supervisor.config.json");
  let default_session_dir = dir.path().join("sessions");
  persist_supervisor_config(
    &path,
    &PersistedSupervisorConfig {
      version: 1,
      socket_path: socket.to_string_lossy().to_string(),
      default_session_dir: Some(default_session_dir.to_string_lossy().to_string()),
    },
  )
  .unwrap();
  let loaded =
    load_supervisor_config(&path, &socket).expect("the unsynced persist stays parseable");
  assert_eq!(
    (
      loaded.version,
      loaded.socket_path,
      loaded.default_session_dir
    ),
    (
      1,
      socket.to_string_lossy().to_string(),
      Some(default_session_dir.to_string_lossy().to_string())
    ),
    "the loaded config matches the unsynced write and belongs to its socket"
  );
}

#[test]
fn durable_create_round_trips() {
  let payload = json!({
      "type": "create",
      "sessionPath": "/a.jsonl",
      "cwd": "/tmp",
      "name": "faux",
      "script": "/script.json",
  });
  let durable = durable_create_command(&payload);
  assert_eq!(durable.session_path.as_deref(), Some("/a.jsonl"));
  let rebuilt = create_command_payload(&durable);
  assert_eq!(rebuilt["type"], "create");
  assert_eq!(rebuilt["sessionPath"], "/a.jsonl");
  assert_eq!(rebuilt["cwd"], "/tmp");
  assert_eq!(rebuilt["name"], "faux");
  assert_eq!(rebuilt["script"], "/script.json");
}

#[test]
fn descriptor_validates_against_socket() {
  let descriptor = WorkerDescriptor {
    version: 2,
    worker_id: "abc123def456".to_string(),
    pid: 42,
    process_start_id: None,
    socket_path: "/tmp/w.sock".to_string(),
    recovery_journal_path: "/tmp/w.recovery.jsonl".to_string(),
    orphan_process_journal_path: None,
    supervisor_socket_path: "/tmp/daemon.sock".to_string(),
    authentication_token: "tok".to_string(),
    worker_instance_id: Some("inst".to_string()),
    root_active_session_id: "abc123def456".to_string(),
    owner_client_id: None,
    root_session_id: None,
    session_file: Some("/a.jsonl".to_string()),
    session_dir: None,
    created_at: "t".to_string(),
    updated_at: "t".to_string(),
    lifecycle: WorkerLifecycle::Ready,
    create_command: DurableDaemonCreateCommand {
      session_path: Some("/a.jsonl".to_string()),
      no_session: None,
      rest: Map::default(),
    },
    consecutive_failures: 0,
    stop_requested_at: None,
    archive_on_stop: None,
    last_failure_at: None,
    last_error: None,
    rest: Map::default(),
  };
  let json = serde_json::to_value(&descriptor).unwrap();
  assert_eq!(json["lifecycle"], "ready");
  assert_eq!(json["workerId"], "abc123def456");
  validate_descriptor(&descriptor, Path::new("/tmp/daemon.sock")).expect("valid");
  assert!(validate_descriptor(&descriptor, Path::new("/tmp/other.sock")).is_err());
}
