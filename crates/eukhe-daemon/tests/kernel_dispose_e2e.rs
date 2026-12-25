use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::json;

#[path = "support/command_client.rs"]
mod command_client;
#[path = "support/daemon.rs"]
mod daemon;
#[path = "support/process.rs"]
mod process;
#[path = "support/process_table.rs"]
mod process_table;
use daemon::supervisor_command;
use process::Daemon;
use process_table::{descends_from, ProcessRow};

fn kernel_pids(table: &[ProcessRow]) -> Vec<u32> {
  let mut found: Vec<u32> = table
    .iter()
    .filter(|row| row.runs(&["-m", "rlm.repl"]))
    .map(|row| row.pid)
    .collect();
  found.sort_unstable();
  found
}

fn await_new_kernel(supervisor: u32, budget: Duration) -> Vec<u32> {
  let deadline = Instant::now() + budget;
  loop {
    let table = process_table::snapshot();
    let fresh: Vec<u32> = kernel_pids(&table)
      .into_iter()
      .filter(|pid| descends_from(&table, *pid, supervisor))
      .collect();
    if !fresh.is_empty() {
      return fresh;
    }
    assert!(
      Instant::now() < deadline,
      "no kernel process appeared under supervisor {supervisor} within the budget"
    );
    std::thread::sleep(Duration::from_millis(100));
  }
}

fn await_kernels_gone(kernels: &[u32], budget: Duration) {
  let deadline = Instant::now() + budget;
  loop {
    let alive: Vec<u32> = kernel_pids(&process_table::snapshot())
      .into_iter()
      .filter(|pid| kernels.contains(pid))
      .collect();
    if alive.is_empty() {
      return;
    }
    assert!(
      Instant::now() < deadline,
      "kernel processes {alive:?} outlived the session-end path (missing dispose)"
    );
    std::thread::sleep(Duration::from_millis(100));
  }
}

fn spawn_supervisor(socket: &Path, agent_dir: &Path, lost_window_ms: &str) -> Daemon {
  std::fs::create_dir_all(agent_dir).expect("agent dir");
  Daemon::spawn_listening(
    supervisor_command(socket, agent_dir)
      .env("EUKHE_CODING_AGENT_DIR", agent_dir)
      .env(
        eukhe_daemon::worker::WORKER_SUPERVISOR_LOST_EXIT_MS_ENV,
        lost_window_ms,
      ),
    socket,
    Duration::from_secs(15),
  )
}

type Client = command_client::Client<120, 240>;

fn write_faux_script(dir: &Path, cell_tail: &str) -> PathBuf {
  let receipts_dir = dir.join("receipts");
  std::fs::create_dir_all(&receipts_dir).expect("receipts dir");
  let receipt = receipts_dir.join("cell.json");
  let cell = format!(
    "open({receipt:?}, \"w\").write(\"kernel alive\")\nprint(\"kernel alive\")\n{cell_tail}",
    receipt = receipt.to_string_lossy(),
  );
  let script = dir.join("faux.json");
  std::fs::write(
    &script,
    json!({
        "engine": "faux",
        "responses": [
            { "content": [
                { "type": "toolCall", "name": "python", "arguments": {
                    "code": cell,
                } },
            ] },
            { "text": "done" },
        ],
    })
    .to_string(),
  )
  .expect("write faux script");
  script
}

fn create_session_with_kernel(client: &mut Client, dir: &Path, script: &Path, id: &str) -> String {
  let sessions_dir = dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).expect("sessions dir");
  client.send_command(
    id,
    &json!({
        "type": "create",
        "config": {
            "cwd": dir.to_string_lossy(),
            "sessionDir": sessions_dir.to_string_lossy(),
            "script": script.to_string_lossy(),
        },
    }),
  );
  let created = client.read_response(id);
  assert_eq!(created["success"], true, "create failed: {created}");
  let session_id = created["data"]["activeSessionId"]
    .as_str()
    .or_else(|| created["data"]["id"].as_str())
    .expect("active session id")
    .to_string();
  let prompt_id = format!("{id}-prompt");
  client.send_command(
    &prompt_id,
    &json!({ "type": "prompt", "activeSessionId": session_id, "message": "run the cell" }),
  );
  let prompted = client.read_response(&prompt_id);
  assert_eq!(prompted["success"], true, "prompt failed: {prompted}");
  let idle_id = format!("{id}-idle");
  client.send_command(
    &idle_id,
    &json!({ "type": "wait_for_idle", "activeSessionId": session_id }),
  );
  let idle = client.read_response(&idle_id);
  assert_eq!(idle["success"], true, "wait_for_idle failed: {idle}");
  session_id
}

fn await_receipt(dir: &Path) {
  let receipt = dir.join("receipts").join("cell.json");
  let deadline = Instant::now() + Duration::from_secs(30);
  loop {
    if let Ok(content) = std::fs::read_to_string(&receipt) {
      assert_eq!(content, "kernel alive");
      return;
    }
    assert!(
      Instant::now() < deadline,
      "kernel cell receipt never appeared at {}",
      receipt.display()
    );
    std::thread::sleep(Duration::from_millis(50));
  }
}

#[test]
fn kill_disposes_the_session_kernel() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let socket = dir.path().join("supervisor.sock");
  let script = write_faux_script(dir.path(), "");

  let daemon = spawn_supervisor(&socket, &agent_dir, "15000");
  let (mut client, hello) = Client::connect(&socket);
  assert_eq!(hello["type"], "daemon_hello");
  let session_id = create_session_with_kernel(&mut client, dir.path(), &script, "c1");

  await_receipt(dir.path());
  let kernels = await_new_kernel(daemon.child.id(), Duration::from_mins(2));

  client.send_command(
    "k1",
    &json!({ "type": "kill", "activeSessionId": session_id }),
  );
  let killed = client.read_response("k1");
  assert_eq!(killed["success"], true, "kill failed: {killed}");

  await_kernels_gone(&kernels, Duration::from_secs(90));
}

#[test]
fn shutdown_disposes_session_kernels_before_the_worker_exits() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let socket = dir.path().join("supervisor.sock");
  let script = write_faux_script(dir.path(), "");

  let daemon = spawn_supervisor(&socket, &agent_dir, "15000");
  let (mut client, hello) = Client::connect(&socket);
  assert_eq!(hello["type"], "daemon_hello");
  let _session_id = create_session_with_kernel(&mut client, dir.path(), &script, "c1");
  await_receipt(dir.path());
  let kernels = await_new_kernel(daemon.child.id(), Duration::from_mins(2));

  client.send_command("sd", &json!({ "type": "shutdown" }));
  let shutdown = client.read_response("sd");
  assert_eq!(shutdown["success"], true, "shutdown failed: {shutdown}");

  await_kernels_gone(&kernels, Duration::from_secs(90));
}

#[test]
fn orphan_exit_disposes_the_kernel_before_the_worker_exits() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let socket = dir.path().join("supervisor.sock");
  let script = write_faux_script(dir.path(), "");

  let mut daemon = spawn_supervisor(&socket, &agent_dir, "5000");
  let (mut client, hello) = Client::connect(&socket);
  assert_eq!(hello["type"], "daemon_hello");
  let _session_id = create_session_with_kernel(&mut client, dir.path(), &script, "c1");
  await_receipt(dir.path());
  let kernels = await_new_kernel(daemon.child.id(), Duration::from_mins(2));

  daemon.child.kill().expect("SIGKILL supervisor");
  let _ = daemon.child.wait();

  await_kernels_gone(&kernels, Duration::from_secs(90));
}

#[test]
fn orphan_exit_disposes_a_wedged_cell_kernel_within_the_bound() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let socket = dir.path().join("supervisor.sock");
  let script = write_faux_script(dir.path(), "import time\ntime.sleep(3600)");

  let mut daemon = spawn_supervisor(&socket, &agent_dir, "2000");
  let (mut client, hello) = Client::connect(&socket);
  assert_eq!(hello["type"], "daemon_hello");
  let sessions_dir = dir.path().join("sessions");
  std::fs::create_dir_all(&sessions_dir).expect("sessions dir");
  client.send_command(
    "c1",
    &json!({
        "type": "create",
        "config": {
            "cwd": dir.path().to_string_lossy(),
            "sessionDir": sessions_dir.to_string_lossy(),
            "script": script.to_string_lossy(),
        },
    }),
  );
  let created = client.read_response("c1");
  assert_eq!(created["success"], true, "create failed: {created}");
  let session_id = created["data"]["activeSessionId"]
    .as_str()
    .or_else(|| created["data"]["id"].as_str())
    .expect("active session id")
    .to_string();
  client.send_command(
    "p1",
    &json!({ "type": "prompt", "activeSessionId": session_id, "message": "wedge the cell" }),
  );
  let prompted = client.read_response("p1");
  assert_eq!(prompted["success"], true, "prompt failed: {prompted}");
  await_receipt(dir.path());
  let kernels = await_new_kernel(daemon.child.id(), Duration::from_mins(2));

  daemon.child.kill().expect("SIGKILL supervisor");
  let _ = daemon.child.wait();

  await_kernels_gone(&kernels, Duration::from_secs(90));
}
