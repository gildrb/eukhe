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
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use eukhe_core::durable::observe::semantic_edges::SemanticEdgeLedgerEvent as LedgerEvent;
use eukhe_types::daemon::agent_roster::summary_work;

use serde_json::{json, Value};

#[path = "support/daemon.rs"]
mod daemon;
#[path = "support/storage.rs"]
mod storage;
use storage::storage_text;
#[path = "support/process.rs"]
mod process;
use daemon::supervisor_command;
use process::Daemon;

fn spawn_supervisor(socket: &Path, agent_dir: &Path) -> Daemon {
  spawn_supervisor_with(socket, agent_dir, &[])
}

/// [`spawn_supervisor`] with `env` set in the supervisor (its workers
/// inherit it).
fn spawn_supervisor_with(socket: &Path, agent_dir: &Path, env: &[(&str, String)]) -> Daemon {
  let mut command = supervisor_command(socket, agent_dir);
  command
    // Hermetic agent dir: the ambient environment exports a real
    // agent dir; point every fallback at the test sandbox instead.
    .env("EUKHE_CODING_AGENT_DIR", agent_dir)
    .env(
      eukhe_daemon::worker::WORKER_SUPERVISOR_LOST_EXIT_MS_ENV,
      "15000",
    );
  for (name, value) in env {
    command.env(name, value);
  }
  Daemon::spawn_listening(&mut command, socket, Duration::from_secs(15))
}

#[path = "support/command_client.rs"]
mod command_client;
#[path = "support/rlm_parent.rs"]
mod rlm_parent;
use rlm_parent::{
  await_receipt, create_parent, rlm_children_rows, roster_summaries, run_turn, spawn_cell,
  wait_until, Client,
};

/// The `list --all` surface: resident summaries plus the passive ledger
/// rows (TS `buildSessionList`).
fn all_roster_summaries(client: &mut Client, id: &str) -> Vec<Value> {
  client.send_command(id, &json!({ "type": "list", "all": true }));
  let list = client.read_response(id);
  assert_eq!(list["success"], true, "list --all failed: {list}");
  list["data"]["sessions"]
    .as_array()
    .cloned()
    .expect("sessions array")
}

/// The child's scripted engine: one held response keeps its task turn
/// running while the parent dies, so the death close lands on a live child
/// (TS closes running children - abort, archive, dispose).
fn write_child_script(dir: &Path) -> PathBuf {
  let script = dir.join("child.json");
  std::fs::write(
    &script,
    json!({ "responses": [ { "text": "kid still working", "delayMs": 30_000 } ] }).to_string(),
  )
  .expect("write child script");
  script
}

/// The parent's faux script whose turns run the spawn cell.
fn write_parent_script(dir: &Path, first_cell: &str) -> PathBuf {
  let script = dir.join("parent.json");
  std::fs::write(
    &script,
    json!({
        "engine": "faux",
        "responses": [
            { "content": [
                { "type": "toolCall", "name": "python", "arguments": { "code": first_cell } },
            ] },
            { "text": "spawn turn done" },
        ],
    })
    .to_string(),
  )
  .expect("write parent script");
  script
}

/// A worker's process id, read from its durable descriptor (the
/// supervisor persists the live pid and its start identity at every
/// spawn). The identity check guards the signal against a stale pid: the
/// process we signal must be the worker that owns `active_session_id`.
fn worker_pid(agent_dir: &Path, socket: &Path, active_session_id: &str) -> u32 {
  let descriptor_path = worker_descriptor_path(agent_dir, socket, active_session_id);
  let descriptor: Value = serde_json::from_str(
    &std::fs::read_to_string(&descriptor_path)
      .unwrap_or_else(|_| panic!("read worker descriptor {}", descriptor_path.display())),
  )
  .expect("worker descriptor json");
  let pid = descriptor["pid"].as_u64().expect("descriptor pid") as u32;
  assert_eq!(
    eukhe_types::platform::process::process_start_id(pid).as_deref(),
    Some(
      descriptor["processStartId"]
        .as_str()
        .expect("descriptor start id")
    ),
    "pid {pid} is not the worker for session {active_session_id}"
  );
  pid
}

/// The durable descriptor of the worker serving `active_session_id`; a
/// stop removes it once the process is provably gone.
fn worker_descriptor_path(agent_dir: &Path, socket: &Path, active_session_id: &str) -> PathBuf {
  eukhe_daemon::descriptor::descriptor_dir(agent_dir, socket)
    .join(format!("{active_session_id}.json"))
}

/// Send `signal` (`KILL`, `STOP`) to the process `pid`.
fn send_signal(pid: u32, signal: &str) {
  let status = Command::new("kill")
    .arg(format!("-{signal}"))
    .arg(pid.to_string())
    .status()
    .expect("run kill");
  assert!(status.success(), "kill -{signal} {pid} failed: {status}");
}

/// A supervisor whose parent session spawned one RLM child that is still
/// running its task turn (its scripted response is held). Fields drop in
/// order: the client and the supervisor before the temp dir.
struct RunningChild {
  client: Client,
  _daemon: Daemon,
  agent_dir: PathBuf,
  socket: PathBuf,
  parent_id: String,
  parent_session_id: String,
  child_id: String,
  child_active_session_id: String,
  _dir: tempfile::TempDir,
}

/// Start a supervisor, create the parent, and run its spawn turn; return
/// once the child is resident in the supervisor and tracked as running by
/// the parent.
fn spawn_running_child() -> RunningChild {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  let socket = dir.path().join("supervisor.sock");
  let receipts = dir.path().join("receipts");
  std::fs::create_dir_all(&receipts).expect("receipts dir");
  let spawn_receipt = receipts.join("spawn.json");
  let spawn_error = receipts.join("spawn.error");

  let child_script = write_child_script(dir.path());
  let parent_script = write_parent_script(dir.path(), &spawn_cell(&spawn_receipt, &spawn_error));
  let daemon = spawn_supervisor(&socket, &agent_dir);
  let (mut client, hello) = Client::connect(&socket);
  assert_eq!(hello["type"], "daemon_hello");
  let parent = create_parent(
    &mut client,
    dir.path(),
    &parent_script,
    &child_script,
    /*session_path*/ None,
    "c1",
  );
  let parent_id = parent["activeSessionId"]
    .as_str()
    .or_else(|| parent["id"].as_str())
    .expect("parent active session id")
    .to_string();
  let parent_session_id = parent["sessionId"]
    .as_str()
    .expect("parent session id")
    .to_string();

  // Turn 1: the kernel cell spawns the child through the parent's own
  // registry (the `rlm.spawn` host surface).
  run_turn(&mut client, &parent_id, "spawn the kid", "t1");
  let spawned: Value =
    serde_json::from_str(&await_receipt(&spawn_receipt)).expect("spawn receipt json");
  let child_id = spawned["rlm_child_id"]
    .as_str()
    .expect("child id")
    .to_string();
  assert!(
    child_id.starts_with("sub-"),
    "the spawn handle must carry the child id: {spawned}"
  );
  assert!(
    !spawn_error.exists(),
    "the spawn cell failed: {}",
    std::fs::read_to_string(&spawn_error).unwrap_or_default()
  );

  // The child runs: its worker session is resident in the supervisor and
  // tracked in the parent's registry.
  let child_row = wait_until(&mut client, Duration::from_mins(1), |client| {
    let rows = rlm_children_rows(client, "g1", &parent_id);
    rows
      .into_iter()
      .find(|row| row["id"] == json!(child_id) && row["status"] == "running")
  });
  assert_eq!(child_row["sessionName"], "kid");
  let supervisor_row = wait_until(&mut client, Duration::from_secs(30), |client| {
    roster_summaries(client, "l1").into_iter().find(|summary| {
      summary["sessionName"] == json!("kid") && summary["runtimeKind"] == "subagent"
    })
  });
  let child_active_session_id = supervisor_row["activeSessionId"]
    .as_str()
    .expect("child active session id")
    .to_string();
  RunningChild {
    client,
    _daemon: daemon,
    agent_dir,
    socket,
    parent_id,
    parent_session_id,
    child_id,
    child_active_session_id,
    _dir: dir,
  }
}

/// The child's durable session text (its storage directory
/// `<child-dir>/<session-id>/`).
fn child_session_text(agent_dir: &Path, parent_session_id: &str, child_id: &str) -> String {
  let child_dir = agent_dir
    .join("session-artifacts")
    .join(parent_session_id)
    .join(child_id);
  let storage = std::fs::read_dir(&child_dir)
    .expect("child session dir")
    .filter_map(std::result::Result::ok)
    .map(|entry| entry.path())
    .find(|path| path.join("main.jsonl").is_file())
    .expect("one child session storage");
  storage_text(&storage)
}

/// A parent worker killed with SIGKILL cannot run any teardown (#246's
/// closes all live in the worker), so the supervisor's death monitoring
/// closes its resident children: the spawned child's worker leaves the
/// roster, its session archives, the respawned parent relists the child
/// as a settled row from the surviving spawn edge, and the child stays
/// visible as a passive ledger row (the close is a plain stop - the
/// spawn edge survives, no delete record).
#[test]
fn sigkill_closes_the_spawned_child_and_passivates_the_row() {
  // Bindings drop in reverse: the client and the supervisor before the
  // temp dir.
  let RunningChild {
    _dir,
    agent_dir,
    socket,
    parent_id,
    parent_session_id,
    child_id,
    child_active_session_id,
    _daemon,
    mut client,
  } = spawn_running_child();

  // The hard kill: SIGKILL bypasses every worker-side close path.
  let pid = worker_pid(&agent_dir, &socket, &parent_id);
  send_signal(pid, "KILL");

  // The supervisor's death monitoring closes the child: its worker
  // leaves the resident roster.
  wait_until(&mut client, Duration::from_mins(1), |client| {
    let summaries = roster_summaries(client, "l2");
    summaries
      .iter()
      .all(|summary| summary["activeSessionId"] != json!(child_active_session_id))
      .then_some(())
  });

  let child_session = child_session_text(&agent_dir, &parent_session_id, &child_id);
  assert!(
    !child_session.contains("\"archived\""),
    "the parent-death close keeps the child's resume entry (no archive): {child_session}"
  );

  wait_until(&mut client, Duration::from_mins(1), |client| {
    rlm_children_rows(client, "g3", &parent_id)
      .into_iter()
      .find(|row| row["id"] == json!(child_id) && row["status"] == "error")
  });

  let passive_row = wait_until(&mut client, Duration::from_secs(30), |client| {
    all_roster_summaries(client, "l3")
      .into_iter()
      .find(|summary| summary["rlmChildId"] == json!(child_id))
  });
  assert_eq!(passive_row["sessionName"], "kid");
  assert_eq!(passive_row["runtimeKind"], "subagent");
  assert_eq!(passive_row["isSessionActive"], false);
  assert_eq!(passive_row["parentActiveSessionId"], json!(parent_id));

  // The ledger carried the close as a stop, never a delete: the spawn
  // record stands and no tombstone exists.
  let ledger_dir = agent_dir.join(eukhe_daemon::rlm_ledger::RLM_LEDGER_DIR);
  let ledger = std::fs::read_dir(&ledger_dir)
    .expect("ledger dir")
    .filter_map(std::result::Result::ok)
    .map(|entry| std::fs::read_to_string(entry.path()).unwrap_or_default())
    .find(|content| content.contains(&child_id))
    .expect("the spawn ledger holds the child edge");
  assert!(
    ledger.contains("\"op\":\"spawn\""),
    "the spawn record must survive: {ledger}"
  );
  assert!(
    !ledger.contains("\"op\":\"delete\""),
    "a parent-death close is a stop, never a ledger delete: {ledger}"
  );
}

/// A child worker that hangs (SIGSTOP) is still stopped when its parent
/// dies: it leaves the parent-death close unanswered for the stop grace,
/// so the supervisor stops its process (SIGTERM, then the group's
/// SIGKILL) well before the responsiveness probe would, keeps its session
/// (no archive), relaunches the parent, and the idle shutdown then
/// commits.
#[test]
fn a_hung_child_of_a_dead_parent_is_stopped_within_the_grace() {
  let RunningChild {
    _dir,
    agent_dir,
    socket,
    parent_id,
    parent_session_id,
    child_id,
    child_active_session_id,
    _daemon,
    mut client,
  } = spawn_running_child();
  let child_pid = worker_pid(&agent_dir, &socket, &child_active_session_id);
  let child_descriptor = worker_descriptor_path(&agent_dir, &socket, &child_active_session_id);
  let parent_pid = worker_pid(&agent_dir, &socket, &parent_id);

  // The child hangs, then its parent dies.
  send_signal(child_pid, "STOP");
  send_signal(parent_pid, "KILL");
  let killed = Instant::now();

  let grace = Duration::from_millis(eukhe_daemon::timeouts::derived().stop_grace_ms);
  let escalation =
    Duration::from_millis(eukhe_daemon::timeouts::WORKER_TERM_GRACE_MS) + Duration::from_secs(10);
  wait_until(&mut client, grace + escalation, |_| {
    (!child_descriptor.exists()).then_some(())
  });
  assert!(
    killed.elapsed() >= grace,
    "the hung child got its stop grace: stopped after {:?}",
    killed.elapsed()
  );

  // Its session stays as after a crash: not archived.
  let child_session = child_session_text(&agent_dir, &parent_session_id, &child_id);
  assert!(
    !child_session.contains("\"archived\""),
    "the stop of a hung orphan keeps its session (no archive): {child_session}"
  );

  wait_until(&mut client, Duration::from_mins(1), |client| {
    rlm_children_rows(client, "g2", &parent_id)
      .into_iter()
      .find(|row| row["id"] == json!(child_id) && row["status"] == "error")
  });
  wait_until(&mut client, Duration::from_mins(1), |client| {
    roster_summaries(client, "l-idle")
      .into_iter()
      .find(|summary| summary["activeSessionId"] == json!(parent_id))
      .filter(|summary| summary_work(summary).is_none())
  });
  client.send_command("stop", &json!({ "type": "shutdown", "ifIdle": true }));
  let stopped = client.read_response("stop");
  if stopped["success"] != true {
    let residents = roster_summaries(&mut client, "l-refused");
    let log = std::fs::read_to_string(eukhe_daemon::paths::daemon_log_path(&socket, &agent_dir))
      .unwrap_or_default();
    panic!(
      "the idle shutdown refused: {stopped}\nresidents: {}\ndaemon log:\n{log}",
      serde_json::to_string_pretty(&residents).unwrap_or_default()
    );
  }
}

/// The kernel cell of the spawn turn for the semantic-edge e2e: spawn one
/// RLM child through the product surface and record its id + session dir.
fn semantic_spawn_cell(receipt: &Path, error_receipt: &Path) -> String {
  format!(
        "import json, traceback\ntry:\n    handle = await rlm.spawn(\"child task text\", name=\"kid\")\n    open({receipt:?}, \"w\").write(json.dumps({{\"rlm_child_id\": handle.rlm_child_id, \"session_dir\": str(handle.session_dir)}}))\n    print(handle.rlm_child_id)\nexcept Exception:\n    open({error_receipt:?}, \"w\").write(traceback.format_exc())\n    raise",
        receipt = receipt.display().to_string(),
        error_receipt = error_receipt.display().to_string(),
    )
}

/// Parse one semantic-edge ledger file into its events. A file that does
/// not exist yet reads as empty: the settle poll runs ahead of the
/// parent's return recording.
fn semantic_ledger(path: &Path) -> Vec<LedgerEvent> {
  let Ok(contents) = std::fs::read_to_string(path) else {
    return Vec::new();
  };
  contents
    .lines()
    .filter(|line| !line.is_empty())
    .map(|line| serde_json::from_str(line).expect("ledger line"))
    .collect()
}

/// A spawned child's ledger names the spawning request, and the parent
/// records the child's return before its next request starts (TS
/// `semanticParentSessionId`/`spawnedByRequestId` +
/// `recordChildReturned`; the spawn runs mid-turn through the product
/// `rlm.spawn` surface, and both engines are real over the faux
/// provider).
#[test]
fn a_spawned_child_ledger_names_its_spawning_request_and_the_parent_records_the_return() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  let socket = dir.path().join("supervisor.sock");
  let receipts = dir.path().join("receipts");
  std::fs::create_dir_all(&receipts).expect("receipts dir");
  let spawn_receipt = receipts.join("spawn.json");
  let spawn_error = receipts.join("spawn.error");

  let child_script = dir.path().join("child.json");
  std::fs::write(
    &child_script,
    json!({
        "engine": "faux",
        "responses": [ { "text": "child reply", "delayMs": 30 } ],
    })
    .to_string(),
  )
  .expect("write child script");
  let parent_script = write_parent_script(
    dir.path(),
    &semantic_spawn_cell(&spawn_receipt, &spawn_error),
  );
  let _daemon = spawn_supervisor(&socket, &agent_dir);
  let (mut client, hello) = Client::connect(&socket);
  assert_eq!(hello["type"], "daemon_hello");
  let parent = create_parent(
    &mut client,
    dir.path(),
    &parent_script,
    &child_script,
    /*session_path*/ None,
    "c1",
  );
  let parent_id = parent["activeSessionId"]
    .as_str()
    .or_else(|| parent["id"].as_str())
    .expect("parent active session id")
    .to_string();
  let parent_session_id = parent["sessionId"]
    .as_str()
    .expect("parent session id")
    .to_string();
  let parent_session_file = parent["sessionFile"]
    .as_str()
    .expect("parent session file")
    .to_string();

  // Turn 1: the kernel cell spawns the child mid-turn through the
  // product `rlm.spawn` surface.
  run_turn(&mut client, &parent_id, "spawn the kid", "t1");
  let spawned: Value =
    serde_json::from_str(&await_receipt(&spawn_receipt)).expect("spawn receipt json");
  assert!(
    !spawn_error.exists(),
    "the spawn cell failed: {}",
    std::fs::read_to_string(&spawn_error).unwrap_or_default()
  );
  let child_id = spawned["rlm_child_id"]
    .as_str()
    .expect("child id")
    .to_string();
  let child_session_dir = spawned["session_dir"]
    .as_str()
    .expect("child session dir")
    .to_string();

  let settle_deadline = Instant::now() + Duration::from_mins(2);
  loop {
    if rlm_children_rows(&mut client, "g1", &parent_id)
      .into_iter()
      .any(|row| row["id"] == json!(child_id) && row["status"] == "done")
    {
      break;
    }
    assert!(
      Instant::now() < settle_deadline,
      "the child never settled: rows {:?}; agent dir {}",
      rlm_children_rows(&mut client, "g1", &parent_id),
      agent_dir.display()
    );
    std::thread::sleep(Duration::from_millis(200));
  }
  let parent_ledger_path = std::path::Path::new(&parent_session_file)
    .parent()
    .and_then(Path::parent)
    .map(|sessions| sessions.join("session-artifacts").join(&parent_session_id))
    .map(|artifacts| artifacts.join("semantic-edges.jsonl"))
    .expect("parent ledger path");
  let child_ledger_path = Path::new(&child_session_dir).join("semantic-edges.jsonl");
  let (parent_ledger, child_ledger) = loop {
    let parent_ledger = semantic_ledger(&parent_ledger_path);
    let child_ledger = semantic_ledger(&child_ledger_path);
    let returned_at = parent_ledger
      .iter()
      .position(|event| matches!(event, LedgerEvent::ChildReturned { .. }));
    let next_turn_started = returned_at.is_some_and(|at| {
      parent_ledger[at + 1..]
        .iter()
        .any(|event| matches!(event, LedgerEvent::RequestStarted { .. }))
    });
    if next_turn_started {
      break (parent_ledger, child_ledger);
    }
    assert!(
            Instant::now() < settle_deadline,
            "the parent never recorded the return and its notice turn: parent {parent_ledger:?}; child {child_ledger:?}"
        );
    std::thread::sleep(Duration::from_millis(200));
  };

  // The parent's first turn is the spawning request (the cell runs
  // inside it, so the anchor names it).
  let spawning_request = parent_ledger
    .iter()
    .find_map(|event| match event {
      LedgerEvent::RequestStarted {
        request_id,
        compaction_id: None,
        ..
      } => Some(request_id.clone()),
      _ => None,
    })
    .expect("the parent's first request_started");
  let child_session_id = child_ledger_session_id(&child_ledger);
  assert_eq!(
    child_ledger.first(),
    Some(&LedgerEvent::SessionRegistered {
      session_id: child_session_id.clone(),
      parent_session_id: Some(parent_session_id),
      spawned_by_request_id: Some(spawning_request.clone()),
    })
  );
  let child_last_committed = child_ledger
    .iter()
    .rev()
    .find_map(|event| match event {
      LedgerEvent::RequestFinished { request_id } => Some(request_id.clone()),
      _ => None,
    })
    .expect("the child committed its reply turn");
  let returned_at = parent_ledger
    .iter()
    .position(|event| {
      matches!(
          event,
          LedgerEvent::ChildReturned {
              session_id: _,
              child_session_id: returned_child,
              request_id,
          } if returned_child == &child_session_id && request_id == &child_last_committed
      )
    })
    .unwrap_or_else(|| panic!("the parent recorded the child's return: {parent_ledger:?}"));
  assert!(
        parent_ledger[..returned_at]
            .iter()
            .any(|event| matches!(event, LedgerEvent::RequestFinished { request_id } if request_id == &spawning_request)),
        "the spawning turn committed before the return: {parent_ledger:?}"
    );
}

/// The durable session id the child's `session_registered` names (the
/// parent-side `child_returned` assertions pin the same id across both
/// ledgers).
fn child_ledger_session_id(ledger: &[LedgerEvent]) -> String {
  ledger
    .iter()
    .find_map(|event| match event {
      LedgerEvent::SessionRegistered { session_id, .. } => Some(session_id.clone()),
      _ => None,
    })
    .expect("the child registered")
}

/// The child sessions the parent's spawns created: one directory per child
/// id under the parent's session artifacts.
fn child_dirs(agent_dir: &Path, parent_session_id: &str) -> Vec<PathBuf> {
  std::fs::read_dir(agent_dir.join("session-artifacts").join(parent_session_id)).map_or_default(
    |entries| {
      entries
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
          path.is_dir()
            && path
              .file_name()
              .is_some_and(|name| name.to_string_lossy().starts_with("sub-"))
        })
        .collect()
    },
  )
}

/// The spawn records of the spawn ledger.
fn ledger_spawns(agent_dir: &Path) -> usize {
  std::fs::read_dir(agent_dir.join(eukhe_daemon::rlm_ledger::RLM_LEDGER_DIR)).map_or_default(
    |entries| {
      entries
        .filter_map(std::result::Result::ok)
        .map(|entry| std::fs::read_to_string(entry.path()).unwrap_or_default())
        .map(|content| content.matches("\"op\":\"spawn\"").count())
        .sum()
    },
  )
}

/// Exactly-once spawns (spec O1, O2, O7): the parent worker dies by
/// `SIGKILL` at the spawn's lifecycle point `point` (`EUKHE_TEST_KILL_AT`:
/// `intended` once the child task and its row are durable, `started` just
/// before the host spawns, `finished` once the spawn's result is durable).
/// The supervisor relaunches the parent, whose child task resumes; its
/// spawn carries the same idempotency key and child identity, so the
/// parent ends with at most one child however many times the spawn ran,
/// and the turn ends.
fn spawn_killed_at(point: &str) -> usize {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  let socket = dir.path().join("supervisor.sock");
  let receipts = dir.path().join("receipts");
  std::fs::create_dir_all(&receipts).expect("receipts dir");
  let marker = dir.path().join("killed");
  let child_script = write_child_script(dir.path());
  let parent_script = write_parent_script(
    dir.path(),
    &spawn_cell(&receipts.join("spawn.json"), &receipts.join("spawn.error")),
  );
  let _daemon = spawn_supervisor_with(
    &socket,
    &agent_dir,
    &[(
      "EUKHE_TEST_KILL_AT",
      format!("spawn:{point}@{}", marker.display()),
    )],
  );
  let (mut client, hello) = Client::connect(&socket);
  assert_eq!(hello["type"], "daemon_hello");
  let parent = create_parent(
    &mut client,
    dir.path(),
    &parent_script,
    &child_script,
    /*session_path*/ None,
    "c1",
  );
  let parent_id = parent["activeSessionId"]
    .as_str()
    .or_else(|| parent["id"].as_str())
    .expect("parent active session id")
    .to_string();
  let parent_session_id = parent["sessionId"]
    .as_str()
    .expect("parent session id")
    .to_string();
  let first_pid = worker_pid(&agent_dir, &socket, &parent_id);
  client.send_command(
    "p1",
    &json!({ "type": "prompt", "activeSessionId": parent_id, "message": "spawn the kid" }),
  );
  let deadline = Instant::now() + Duration::from_mins(2);
  while !marker.exists() {
    assert!(Instant::now() < deadline, "spawn:{point} was never reached");
    std::thread::sleep(Duration::from_millis(20));
  }
  // The relaunched parent serves the session again and its turn ends.
  wait_until(&mut client, Duration::from_mins(2), |_| {
    let pid = std::panic::catch_unwind(|| worker_pid(&agent_dir, &socket, &parent_id)).ok()?;
    (pid != first_pid).then_some(())
  });
  let mut attempt = 0;
  wait_until(&mut client, Duration::from_mins(2), |client| {
    attempt += 1;
    let id = format!("idle-{attempt}");
    client.send_command(
      &id,
      &json!({ "type": "wait_for_idle", "activeSessionId": parent_id }),
    );
    (client.read_response(&id)["success"] == true).then_some(())
  });
  // The resumed child task settles: its spawn ran at most once more.
  std::thread::sleep(Duration::from_secs(2));
  let children = child_dirs(&agent_dir, &parent_session_id);
  assert!(
    children.len() <= 1,
    "one spawn, at most one child: {children:?}"
  );
  assert!(
    ledger_spawns(&agent_dir) <= 1,
    "at most one spawn record in the ledger"
  );
  let rows = rlm_children_rows(&mut client, "rows", &parent_id);
  assert!(rows.len() <= 1, "at most one tracked child: {rows:?}");
  client.send_command(
    "ledger",
    &json!({ "type": "get_unknown_effects", "activeSessionId": parent_id }),
  );
  let ledger = client.read_response("ledger");
  assert_eq!(ledger["success"], true, "get_unknown_effects: {ledger}");
  let spawns: Vec<&Value> = ledger["data"]["effects"]
    .as_array()
    .map_or_default(|effects| {
      effects
        .iter()
        .filter(|effect| effect["kind"] == "spawn")
        .collect()
    });
  assert!(spawns.is_empty(), "a spawn left unknown: {ledger}");
  children.len()
}

#[test]
fn a_spawn_killed_at_its_intent_creates_at_most_one_child() {
  spawn_killed_at("intended");
}

#[test]
fn a_spawn_killed_before_the_host_spawns_creates_at_most_one_child() {
  spawn_killed_at("started");
}

#[test]
fn a_spawn_killed_after_its_result_creates_exactly_one_child() {
  assert_eq!(spawn_killed_at("finished"), 1);
}
