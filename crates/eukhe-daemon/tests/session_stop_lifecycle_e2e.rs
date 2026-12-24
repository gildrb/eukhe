#![allow(clippy::large_futures)]
#![allow(
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]
// The fn-length threshold is a style gate, not correctness; the structure
// campaign owns the god-fn splits as a follow-up.
#![allow(clippy::too_many_lines)]
// API-shape opinions, not defects; the surfaces are deliberate.
#![allow(
  clippy::unnecessary_wraps,
  clippy::zero_sized_map_values,
  clippy::struct_excessive_bools,
  clippy::struct_field_names
)]
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

#[path = "support/command_client.rs"]
mod command_client;
#[path = "support/listed_sessions.rs"]
mod listed_sessions;
#[path = "support/supervisor.rs"]
mod supervisor;
use supervisor::spawn_supervisor;

const TASK: &str = "keep the lane alive until merged";

/// One client connection over the supervisor socket.
type Client = command_client::Client<300, 300>;

/// One faux-scripted session over the daemon: its identities — the active
/// id (the worker's addressable id) and the durable session id (the
/// session-file stem and the artifact-partition key, the uuid the create
/// answers as `sessionId`).
struct Session {
  agent_dir: PathBuf,
  #[allow(dead_code)]
  active_id: String,
  session_id: String,
}

fn create_session(
  client: &mut Client,
  id: &str,
  dir: &Path,
  agent_dir: &Path,
  script: &Path,
  name: &str,
) -> Session {
  let sessions_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).expect("session dir");
  let created = client.exchange(
    id,
    &json!({
        "type": "create",
        "config": {
            "cwd": dir.to_string_lossy(),
            "sessionDir": sessions_dir.to_string_lossy(),
            "script": script.to_string_lossy(),
            "name": name,
        },
    }),
  );
  assert_eq!(created["success"], true, "create failed: {created}");
  let active_id = created["data"]["activeSessionId"]
    .as_str()
    .or_else(|| created["data"]["id"].as_str())
    .expect("active session id")
    .to_string();
  let session_id = created["data"]["sessionId"]
    .as_str()
    .expect("durable session id")
    .to_string();
  Session {
    agent_dir: agent_dir.to_path_buf(),
    active_id,
    session_id,
  }
}

impl Session {
  /// The session's durable storage (`<sessions>/<id>/`).
  fn session_file(&self) -> PathBuf {
    self.agent_dir.join("sessions").join(&self.session_id)
  }

  fn scheduled_jobs_path(&self) -> PathBuf {
    self
      .agent_dir
      .join("session-artifacts")
      .join(&self.session_id)
      .join("scheduled-jobs.json")
  }

  /// The session's catalog state (`archived` after a kill, else
  /// `active`), folded from the storage's session document by the
  /// catalog reader (the old test scanned `session_state` rows).
  fn session_state(&self) -> String {
    eukhe_daemon::session_store::read_session_info(&self.session_file())
      .and_then(|info| info.state)
      .unwrap_or_default()
  }

  /// The main conversation's `eukhe.autonomous` document (the durable
  /// run state the continuation loop writes), read through the
  /// read-only storage view.
  fn autonomous_record(&self) -> Option<Value> {
    let runtime = tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .build()
      .expect("reader runtime");
    let location = eukhe_core::durable::SessionLocation::Durable(self.session_file());
    let cx = &eukhe_chord::context::BACKGROUND_CONTEXT;
    runtime.block_on(async {
      let main = eukhe_core::durable::read_main_transcript(&location, cx)
        .await
        .expect("session storage readable")
        .main;
      eukhe_core::durable::read_session_document(
        &location,
        &eukhe_core::durable::autonomous::AUTONOMOUS_DOC,
        main,
        cx,
      )
      .await
      .expect("autonomous document readable")
      .map(|run| serde_json::to_value(run).expect("autonomous json"))
    })
  }

  /// The storage's commit count: every commit appends one marker line to
  /// its `main.jsonl` (the old test counted the session file's rows).
  fn file_rows(&self) -> usize {
    std::fs::read_to_string(self.session_file().join("main.jsonl"))
      .expect("session storage readable")
      .lines()
      .filter(|line| !line.trim().is_empty())
      .count()
  }

  fn job_status(&self) -> Option<String> {
    let content = std::fs::read_to_string(self.scheduled_jobs_path()).ok()?;
    let value: Value = serde_json::from_str(&content).ok()?;
    value["jobs"][0]["status"].as_str().map(str::to_string)
  }
}

/// A killed session with an autonomous run and a heartbeat stays dead
/// across the supervisor restart: its scheduled jobs cancel at the kill
/// (durable store rows), its session file archives, the boot re-arm never
/// wakes it, the tombstoned-stop adoption finishes the stop instead of
/// relaunching the killed worker, and its autonomous run state freezes (no
/// continuation). The crashed sibling (no stop) comes back — the wake
/// model survives crashes; only the stop kills it.
#[test]
fn kill_cancels_auto_and_heartbeat_and_no_wake_revives_the_session() {
  let root = tempfile::TempDir::new().expect("temp dir");
  let dir = root.path().to_path_buf();
  let agent_dir = dir.join("agent");
  let socket = dir.join("stop.sock");
  let script = dir.join("faux.json");
  std::fs::write(
    &script,
    json!({
        "engine": "faux",
        "responses": [
            { "text": "the lane works on" },
            { "text": "the lane works on" },
            { "text": "the lane works on" },
            { "text": "the lane works on" },
            { "text": "the lane works on" },
            { "text": "the lane works on" },
            { "text": "the lane works on" },
            { "text": "the lane works on" },
        ]
    })
    .to_string(),
  )
  .expect("write faux script");

  // The first daemon generation: sessions A (`/auto` + heartbeat) and B
  // (heartbeat) over one supervisor.
  let supervisor = spawn_supervisor(&socket, &agent_dir);
  let mut client = Client::connect_checked(&socket);
  let a = create_session(&mut client, "c-a", &dir, &agent_dir, &script, "stop-lane-a");
  let b = create_session(&mut client, "c-b", &dir, &agent_dir, &script, "stop-lane-b");

  let (planted_path, planted_content) = {
    let descriptor_dir = eukhe_daemon::descriptor::descriptor_dir(&agent_dir, &socket);
    let found = std::fs::read_dir(&descriptor_dir)
      .expect("descriptor dir readable")
      .filter_map(Result::ok)
      .map(|entry| entry.path())
      .find(|path| {
        path.extension().and_then(|extension| extension.to_str()) == Some("json")
          && std::fs::read_to_string(path).is_ok_and(|content| content.contains(&a.session_id))
      })
      .expect("A's pre-kill worker descriptor");
    let content = std::fs::read_to_string(&found).expect("descriptor readable");
    (found, content)
  };
  let descriptor_dir = eukhe_daemon::descriptor::descriptor_dir(&agent_dir, &socket);

  // A: the zombie-orchestrator shape — an autonomous run plus a
  // lane-liveness heartbeat.
  let started = client.exchange(
    "a-auto",
    &json!({
        "type": "prompt_and_wait",
        "activeSessionId": a.active_id,
        "message": format!("/auto {TASK}"),
    }),
  );
  assert_eq!(started["success"], true, "/auto start failed: {started}");
  assert!(
    a.autonomous_record()
      .is_some_and(|run| run["enabled"] == true),
    "the started run persisted its state"
  );
  let heartbeat = client.exchange(
    "a-hb",
    &json!({
        "type": "heartbeat_set",
        "activeSessionId": a.active_id,
        "schedule": "every 10s",
        "prompt": "liveness ping",
    }),
  );
  assert_eq!(
    heartbeat["success"], true,
    "heartbeat_set failed: {heartbeat}"
  );
  assert_eq!(a.job_status().as_deref(), Some("active"));

  // B: the crashed sibling — a heartbeat, no stop.
  let heartbeat = client.exchange(
    "b-hb",
    &json!({
        "type": "heartbeat_set",
        "activeSessionId": b.active_id,
        "schedule": "every 10s",
        "prompt": "liveness ping",
    }),
  );
  assert_eq!(
    heartbeat["success"], true,
    "sibling heartbeat failed: {heartbeat}"
  );
  assert_eq!(b.job_status().as_deref(), Some("active"));

  // THE STOP: A dies through the wire kill. Its jobs cancel durably
  // (TS cancelScheduledJobsForSession) and its file archives.
  let killed = client.exchange(
    "a-kill",
    &json!({ "type": "kill", "activeSessionId": a.active_id }),
  );
  assert_eq!(killed["success"], true, "kill failed: {killed}");
  let deadline = Instant::now() + Duration::from_secs(10);
  loop {
    let status = a.job_status();
    if status.as_deref() == Some("cancelled") || Instant::now() > deadline {
      assert_eq!(
        status.as_deref(),
        Some("cancelled"),
        "the killed session's heartbeat never cancelled"
      );
      break;
    }
    std::thread::sleep(Duration::from_millis(50));
  }
  assert_eq!(a.session_state(), "archived");
  let run_at_kill = a.autonomous_record();
  let file_rows_at_kill = a.file_rows();

  let mut tombstoned: Value = serde_json::from_str(&planted_content).expect("A's descriptor json");
  tombstoned["stopRequestedAt"] = json!("2026-09-23T00:00:00.000Z");
  tombstoned["archiveOnStop"] = json!(true);
  let planted_content = tombstoned.to_string();
  drop(client);
  drop(supervisor);
  let mut worker_pids: Vec<u64> = Vec::new();
  if let Some(pid) = tombstoned["pid"].as_u64() {
    worker_pids.push(pid);
  }
  for entry in std::fs::read_dir(&descriptor_dir)
    .expect("descriptor dir readable")
    .filter_map(Result::ok)
  {
    let path = entry.path();
    if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
      continue;
    }
    let Ok(content) = std::fs::read_to_string(&path) else {
      continue;
    };
    if !content.contains(&b.session_id) {
      continue;
    }
    let Ok(value) = serde_json::from_str::<Value>(&content) else {
      continue;
    };
    // A mid-write artifact (the atomic persist's temp file or a
    // half-flushed descriptor) carries no pid: nothing to signal.
    if let Some(pid) = value["pid"].as_u64() {
      worker_pids.push(pid);
    }
  }
  for pid in worker_pids {
    let _ = Command::new("kill").arg("-9").arg(pid.to_string()).status();
  }
  // A's stop tombstone is in place for the next boot's adoption scan.
  std::fs::write(&planted_path, planted_content).expect("replant the tombstoned descriptor");
  let stopped_socket = PathBuf::from(tombstoned["socketPath"].as_str().expect("socket path"));
  std::fs::remove_file(&stopped_socket).ok();
  let _silent_impostor = UnixListener::bind(&stopped_socket).expect("bind silent impostor");
  std::fs::remove_file(&socket).ok();

  // The second generation: the adoption scan must finish A's stop (the
  // tombstone) and relaunch B (the plain crash).
  let supervisor = spawn_supervisor(&socket, &agent_dir);
  let mut client = Client::connect_checked(&socket);

  // The tombstoned stop finishes instead of relaunching: the planted
  // descriptor goes away.
  let deadline = Instant::now() + Duration::from_secs(20);
  while planted_path.exists() && Instant::now() < deadline {
    std::thread::sleep(Duration::from_millis(100));
  }
  assert!(
    !planted_path.exists(),
    "the tombstoned stop's adoption never finished (the descriptor survived)"
  );

  // The crashed sibling comes back (the adoption relaunch, or the boot
  // re-arm waking its due heartbeat): the wake model survives crashes.
  let deadline = Instant::now() + Duration::from_secs(30);
  loop {
    let sessions = client.listed_sessions();
    if sessions
      .iter()
      .any(|(active, id)| *active == b.active_id || *id == b.session_id)
    {
      break;
    }
    assert!(
      Instant::now() < deadline,
      "the crashed sibling never came back (the wake model must survive crashes)"
    );
    std::thread::sleep(Duration::from_millis(200));
  }

  // THE ACCEPTANCE: the killed session never revives across the window
  // (an active `every 10s` heartbeat would have woken it within the window).
  let window = Instant::now() + Duration::from_secs(12);
  while Instant::now() < window {
    let sessions = client.listed_sessions();
    assert!(
      !sessions
        .iter()
        .any(|(active, id)| *active == a.active_id || *id == a.session_id),
      "the killed session resurrected: {sessions:?}"
    );
    std::thread::sleep(Duration::from_millis(500));
  }
  assert_eq!(
    a.autonomous_record(),
    run_at_kill,
    "the stopped session's autonomous run churned on"
  );
  assert_eq!(
    a.file_rows(),
    file_rows_at_kill,
    "the stopped session's file grew after the kill"
  );
  // The durable cancel + archived state held across the restart.
  assert_eq!(a.job_status().as_deref(), Some("cancelled"));
  assert_eq!(a.session_state(), "archived");
  drop(client);
  drop(supervisor);
}
