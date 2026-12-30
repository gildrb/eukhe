use super::*;

struct RevivalFixture {
  worker_id: String,
  session_file: PathBuf,
  session_bytes: Vec<u8>,
}

fn write_revival_fixture(
  dir: &Path,
  agent_dir: &Path,
  socket: &Path,
  session_state: &str,
  lifecycle: &str,
  busy_recorded_at: &str,
) -> RevivalFixture {
  let sessions_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).expect("sessions dir");
  let worker_id = format!("w{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
  let session_id = uuid::Uuid::now_v7().to_string();
  let at = "2026-01-01T00:00:00.000Z";
  let lines = [
    json!({"type": "session", "version": 3, "id": session_id, "timestamp": at,
            "cwd": dir.to_string_lossy()}),
    json!({"type": "message", "id": "m0", "parentId": null, "timestamp": at,
            "message": {"role": "user", "content": "lane work", "timestamp": 1u64}}),
    json!({"type": "session_state", "id": "s0", "parentId": "m0", "timestamp": at,
            "state": {"status": session_state}}),
  ];
  let session_file = sessions_dir.join(format!("{session_id}.jsonl"));
  let mut body = String::new();
  for line in &lines {
    body.push_str(&line.to_string());
    body.push('\n');
  }
  std::fs::write(&session_file, body).expect("session file");
  let session_bytes = std::fs::read(&session_file).expect("session bytes");

  let script = dir.join(format!("{worker_id}-script.json"));
  std::fs::write(
    &script,
    json!({ "responses": [ { "text": "ok", "delayMs": 10 } ] }).to_string(),
  )
  .expect("write script");

  let descriptor_dir = eukhe_daemon::descriptor::descriptor_dir(agent_dir, socket);
  std::fs::create_dir_all(&descriptor_dir).expect("descriptor dir");
  let journal_path = descriptor_dir.join(format!("{worker_id}.recovery.jsonl"));
  std::fs::write(
    &journal_path,
    json!({
        "activeSessionId": worker_id,
        "sessionId": session_id,
        "sessionFile": session_file.to_string_lossy(),
        "busy": true,
        "operation": "create",
        "recordedAt": busy_recorded_at,
    })
    .to_string()
      + "\n",
  )
  .expect("write journal");
  let now = eukhe_daemon::util::now_iso();
  std::fs::write(
    descriptor_dir.join(format!("{worker_id}.json")),
    json!({
        "version": 2,
        "workerId": worker_id,
        "pid": 4_194_303u64,
        "socketPath": dir.join(format!("{worker_id}.sock")).to_string_lossy(),
        "recoveryJournalPath": journal_path.to_string_lossy(),
        "supervisorSocketPath": socket.to_string_lossy(),
        "authenticationToken": format!("token-{worker_id}"),
        "rootActiveSessionId": worker_id,
        "rootSessionId": session_id,
        "sessionFile": session_file.to_string_lossy(),
        "sessionDir": sessions_dir.to_string_lossy(),
        "createdAt": now,
        "updatedAt": now,
        "lifecycle": lifecycle,
        "createCommand": {
            "sessionPath": session_file.to_string_lossy(),
            "cwd": dir.to_string_lossy(),
            "sessionDir": sessions_dir.to_string_lossy(),
            "script": script.to_string_lossy(),
        },
        "consecutiveFailures": 0,
    })
    .to_string(),
  )
  .expect("write descriptor");
  RevivalFixture {
    worker_id,
    session_file,
    session_bytes,
  }
}

fn boot_and_observe(agent_dir: &Path, socket: &Path) -> (Daemon, PathBuf, String) {
  let daemon = spawn_supervisor(socket, agent_dir);
  let log_path = eukhe_daemon::paths::daemon_log_path(socket, agent_dir);
  let boot_before = eukhe_daemon::util::now_iso();
  let deadline = Instant::now() + Duration::from_secs(5);
  while !std::fs::read_to_string(&log_path)
    .unwrap_or_default()
    .contains("not revived")
    && Instant::now() < deadline
  {
    std::thread::sleep(Duration::from_millis(50));
  }
  (daemon, log_path, boot_before)
}

#[test]
fn plain_boot_parks_stale_busy_evidence() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("daemon.sock");
  let agent_dir = dir.path().join("agent");
  let busy_at =
    eukhe_daemon::util::iso_from_unix_ms(eukhe_daemon::util::now_ms() - 5 * 60 * 60 * 1000);
  let fixture = write_revival_fixture(dir.path(), &agent_dir, &socket, "active", "ready", &busy_at);

  let (_supervisor, log_path, boot_before) = boot_and_observe(&agent_dir, &socket);

  let park_line = format!(
        "session worker {} not revived: its busy evidence is stale (recorded {busy_at}); not revived (reopens on the next client open)",
        fixture.worker_id
    );
  let deadline = Instant::now() + Duration::from_secs(5);
  while !std::fs::read_to_string(&log_path)
    .unwrap_or_default()
    .contains(&park_line)
  {
    assert!(
      Instant::now() < deadline,
      "stale-evidence worker never parked: {park_line}; log: {}",
      std::fs::read_to_string(&log_path).unwrap_or_default()
    );
    std::thread::sleep(Duration::from_millis(50));
  }
  assert!(
    workers_registered_since(&log_path, &boot_before).is_empty(),
    "the stale-evidence worker resurrected"
  );
  let (mut client, _hello) = Client::connect(&socket);
  client.send_command("list1", &json!({ "type": "list" }));
  let list = client.read_response("list1");
  assert_eq!(list["success"], true, "list failed: {list}");
  let listed = list["data"]["sessions"].as_array().expect("sessions");
  assert!(
    listed.is_empty(),
    "the parked session must not come back as a worker"
  );
  assert_eq!(
    std::fs::read(&fixture.session_file).expect("session bytes"),
    fixture.session_bytes,
    "the parked session file must stay byte-identical"
  );
}

#[test]
fn plain_boot_never_revives_a_stopped_session() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("daemon.sock");
  let agent_dir = dir.path().join("agent");
  let busy_at = eukhe_daemon::util::now_iso();
  let fixture = write_revival_fixture(
    dir.path(),
    &agent_dir,
    &socket,
    "archived",
    "ready",
    &busy_at,
  );

  let (_supervisor, log_path, boot_before) = boot_and_observe(&agent_dir, &socket);

  let park_line = format!(
        "session worker {} not revived: its session is archived (stopped); not revived (reopens on the next client open)",
        fixture.worker_id
    );
  let deadline = Instant::now() + Duration::from_secs(5);
  while !std::fs::read_to_string(&log_path)
    .unwrap_or_default()
    .contains(&park_line)
  {
    assert!(
      Instant::now() < deadline,
      "stopped session never parked: {park_line}; log: {}",
      std::fs::read_to_string(&log_path).unwrap_or_default()
    );
    std::thread::sleep(Duration::from_millis(50));
  }
  assert!(
    workers_registered_since(&log_path, &boot_before).is_empty(),
    "the stopped session resurrected as a worker"
  );
  assert_eq!(
    std::fs::read(&fixture.session_file).expect("session bytes"),
    fixture.session_bytes,
    "the archived session file must stay byte-identical"
  );
}

#[test]
fn plain_boot_never_revives_a_given_up_worker() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("daemon.sock");
  let agent_dir = dir.path().join("agent");
  let busy_at = eukhe_daemon::util::now_iso();
  let fixture = write_revival_fixture(
    dir.path(),
    &agent_dir,
    &socket,
    "active",
    "failed",
    &busy_at,
  );

  let (_supervisor, log_path, boot_before) = boot_and_observe(&agent_dir, &socket);

  let park_line = format!(
        "session worker {} not revived: was failed at the last give-up; not revived (reopens on the next client open)",
        fixture.worker_id
    );
  let deadline = Instant::now() + Duration::from_secs(5);
  while !std::fs::read_to_string(&log_path)
    .unwrap_or_default()
    .contains(&park_line)
  {
    assert!(
      Instant::now() < deadline,
      "given-up worker never parked: {park_line}; log: {}",
      std::fs::read_to_string(&log_path).unwrap_or_default()
    );
    std::thread::sleep(Duration::from_millis(50));
  }
  assert!(
    workers_registered_since(&log_path, &boot_before).is_empty(),
    "the given-up worker resurrected"
  );
}

#[test]
fn plain_boot_still_revives_fresh_busy_evidence() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("daemon.sock");
  let agent_dir = dir.path().join("agent");
  let busy_at = eukhe_daemon::util::now_iso();
  let fixture = write_revival_fixture(dir.path(), &agent_dir, &socket, "active", "ready", &busy_at);

  let mut daemon = spawn_supervisor(&socket, &agent_dir);
  let log_path = eukhe_daemon::paths::daemon_log_path(&socket, &agent_dir);
  let boot_before = eukhe_daemon::util::now_iso();

  let deadline = Instant::now() + Duration::from_secs(15);
  loop {
    let registered = distinct(workers_registered_since(&log_path, &boot_before));
    if registered == vec![fixture.worker_id.clone()] {
      break;
    }
    assert!(
      Instant::now() < deadline,
      "fresh-busy worker did not revive ({boot_before}): {registered:?}; log: {}",
      std::fs::read_to_string(&log_path).unwrap_or_default()
    );
    std::thread::sleep(Duration::from_millis(100));
  }

  let (mut client, _hello) = Client::connect(&socket);
  let relaunched = load_worker_descriptor(&agent_dir, &socket, &fixture.worker_id);
  client.send_command("sd", &json!({ "type": "shutdown" }));
  let shutdown = client.read_response("sd");
  assert_eq!(shutdown["success"], true, "shutdown failed: {shutdown}");
  let deadline = Instant::now() + Duration::from_secs(10);
  while daemon.child.try_wait().expect("try wait").is_none() {
    assert!(Instant::now() < deadline, "supervisor exited");
    std::thread::sleep(Duration::from_millis(50));
  }
  let deadline = Instant::now() + Duration::from_secs(10);
  while process_alive(relaunched.pid) {
    assert!(
      Instant::now() < deadline,
      "relaunched worker leaked after shutdown"
    );
    std::thread::sleep(Duration::from_millis(50));
  }
}

#[test]
fn a_failed_boot_revival_retries_under_the_restart_budget() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("daemon.sock");
  let agent_dir = dir.path().join("agent");
  let busy_at = eukhe_daemon::util::now_iso();
  let fixture = write_revival_fixture(dir.path(), &agent_dir, &socket, "active", "ready", &busy_at);
  let cwd = dir.path().join("created-later");
  let descriptor_path = eukhe_daemon::descriptor::descriptor_dir(&agent_dir, &socket)
    .join(format!("{}.json", fixture.worker_id));
  let mut descriptor: Value =
    serde_json::from_slice(&std::fs::read(&descriptor_path).expect("descriptor"))
      .expect("descriptor json");
  descriptor["createCommand"]["cwd"] = json!(cwd.to_string_lossy());
  std::fs::write(&descriptor_path, descriptor.to_string()).expect("rewrite descriptor");

  let _daemon = spawn_supervisor(&socket, &agent_dir);
  let log_path = eukhe_daemon::paths::daemon_log_path(&socket, &agent_dir);
  let boot_before = eukhe_daemon::util::now_iso();
  let failed_line = format!("could not adopt worker {}", fixture.worker_id);
  let deadline = Instant::now() + Duration::from_secs(15);
  while !std::fs::read_to_string(&log_path)
    .unwrap_or_default()
    .contains(&failed_line)
  {
    assert!(
      Instant::now() < deadline,
      "the first relaunch did not fail: {failed_line}; log: {}",
      std::fs::read_to_string(&log_path).unwrap_or_default()
    );
    std::thread::sleep(Duration::from_millis(50));
  }
  std::fs::create_dir_all(&cwd).expect("create the cwd");

  let deadline = Instant::now() + Duration::from_secs(15);
  loop {
    let registered = distinct(workers_registered_since(&log_path, &boot_before));
    if registered == vec![fixture.worker_id.clone()] {
      break;
    }
    assert!(
      Instant::now() < deadline,
      "the failed revival was never retried: {registered:?}; log: {}",
      std::fs::read_to_string(&log_path).unwrap_or_default()
    );
    std::thread::sleep(Duration::from_millis(100));
  }
}

#[cfg(target_os = "linux")]
#[test]
fn an_unreachable_live_worker_is_stopped_then_relaunched() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("daemon.sock");
  let agent_dir = dir.path().join("agent");
  let busy_at = eukhe_daemon::util::now_iso();
  let fixture = write_revival_fixture(dir.path(), &agent_dir, &socket, "active", "ready", &busy_at);
  let holder = std::process::Command::new("sleep")
    .arg("600")
    .spawn()
    .expect("spawn the holder");
  let holder_pid = holder.id();
  let start_id =
    eukhe_daemon::lease::get_process_start_id(holder_pid).expect("the holder's start id");
  let holder_exit = std::thread::spawn(move || {
    let mut holder = holder;
    holder.wait().expect("wait for the holder")
  });
  let worker_socket = dir.path().join(format!("{}.sock", fixture.worker_id));
  let listener =
    std::os::unix::net::UnixListener::bind(&worker_socket).expect("bind the worker socket");
  std::thread::spawn(move || {
    for stream in listener.incoming() {
      drop(stream);
    }
  });
  let descriptor_path = eukhe_daemon::descriptor::descriptor_dir(&agent_dir, &socket)
    .join(format!("{}.json", fixture.worker_id));
  let mut descriptor: Value =
    serde_json::from_slice(&std::fs::read(&descriptor_path).expect("descriptor"))
      .expect("descriptor json");
  descriptor["pid"] = json!(holder_pid);
  descriptor["processStartId"] = json!(start_id);
  descriptor["buildId"] = json!(eukhe_build_info::DAEMON_BUILD_ID);
  std::fs::write(&descriptor_path, descriptor.to_string()).expect("rewrite descriptor");

  let _daemon = spawn_supervisor(&socket, &agent_dir);
  let log_path = eukhe_daemon::paths::daemon_log_path(&socket, &agent_dir);
  let boot_before = eukhe_daemon::util::now_iso();
  let unreachable_line = format!(
    "session worker {} is alive but unreachable",
    fixture.worker_id
  );
  let deadline = Instant::now() + Duration::from_secs(30);
  while !std::fs::read_to_string(&log_path)
    .unwrap_or_default()
    .contains(&unreachable_line)
  {
    assert!(
      Instant::now() < deadline,
      "the boot never gave up on the unreachable worker; log: {}",
      std::fs::read_to_string(&log_path).unwrap_or_default()
    );
    std::thread::sleep(Duration::from_millis(50));
  }
  std::fs::remove_file(&worker_socket).expect("unlink the holder's socket");

  let deadline = Instant::now() + Duration::from_secs(30);
  loop {
    let registered = distinct(workers_registered_since(&log_path, &boot_before));
    if registered == vec![fixture.worker_id.clone()] {
      break;
    }
    assert!(
      Instant::now() < deadline,
      "the unreachable worker's session never relaunched: {registered:?}; log: {}",
      std::fs::read_to_string(&log_path).unwrap_or_default()
    );
    std::thread::sleep(Duration::from_millis(100));
  }
  let status = holder_exit.join().expect("the holder's reaper");
  assert!(!status.success(), "the holder was stopped: {status:?}");
}
