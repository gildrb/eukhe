use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

#[path = "support/supervisor.rs"]
mod supervisor;
use supervisor::process::Daemon;
use supervisor::spawn_local as spawn_supervisor;

#[path = "support/command_client.rs"]
mod command_client;
type Client = command_client::Client<120, 240>;

fn rlm_children_rows(client: &mut Client, id: &str, parent: &str) -> Vec<Value> {
  client.send_command(
    id,
    &json!({ "type": "get_rlm_children", "activeSessionId": parent }),
  );
  let response = client.read_response(id);
  assert_eq!(
    response["success"], true,
    "get_rlm_children failed: {response}"
  );
  response["data"]["children"]
    .as_array()
    .cloned()
    .expect("children array")
}

fn run_turn(client: &mut Client, session_id: &str, message: &str, id: &str) {
  client.send_command(
    id,
    &json!({ "type": "prompt", "activeSessionId": session_id, "message": message }),
  );
  let prompted = client.read_response(id);
  assert_eq!(prompted["success"], true, "prompt failed: {prompted}");
  let idle_id = format!("{id}-idle");
  client.send_command(
    &idle_id,
    &json!({ "type": "wait_for_idle", "activeSessionId": session_id }),
  );
  let idle = client.read_response(&idle_id);
  assert_eq!(idle["success"], true, "wait_for_idle failed: {idle}");
}

fn await_receipt(receipt: &Path) -> String {
  let deadline = Instant::now() + Duration::from_secs(60);
  loop {
    if let Ok(content) = std::fs::read_to_string(receipt) {
      return content;
    }
    assert!(
      Instant::now() < deadline,
      "kernel cell receipt never appeared at {}",
      receipt.display()
    );
    std::thread::sleep(Duration::from_millis(50));
  }
}

fn spawn_cell(receipt: &Path, error_receipt: &Path) -> String {
  format!(
        "import json, traceback\ntry:\n    handle = await rlm.spawn(\"run the lane task\", name=\"kid\")\n    open({receipt:?}, \"w\").write(json.dumps({{\"rlm_child_id\": handle.rlm_child_id}}))\n    print(handle.rlm_child_id)\nexcept Exception:\n    open({error_receipt:?}, \"w\").write(traceback.format_exc())\n    raise",
        receipt = receipt.display().to_string(),
        error_receipt = error_receipt.display().to_string(),
    )
}

fn write_child_script(dir: &Path) -> PathBuf {
  let script = dir.join("child.json");
  std::fs::write(
    &script,
    json!({ "responses": [ { "text": "kid done", "delayMs": 5_000 } ] }).to_string(),
  )
  .expect("write child script");
  script
}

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
            { "text": "notice seen" },
        ],
    })
    .to_string(),
  )
  .expect("write parent script");
  script
}

fn create_parent(
  client: &mut Client,
  dir: &Path,
  parent_script: &Path,
  child_script: &Path,
  id: &str,
) -> Value {
  let sessions_dir = dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).expect("sessions dir");
  client.send_command(
    id,
    &json!({
        "type": "create",
        "name": "parent",
        "config": {
            "cwd": dir.to_string_lossy(),
            "sessionDir": sessions_dir.to_string_lossy(),
            "script": parent_script.to_string_lossy(),
            "childScript": child_script.to_string_lossy(),
        },
    }),
  );
  let created = client.read_response(id);
  assert_eq!(created["success"], true, "create parent failed: {created}");
  created["data"].clone()
}

fn messages_text(client: &mut Client, id: &str, parent_id: &str) -> String {
  client.send_command(
    id,
    &json!({ "type": "get_messages", "activeSessionId": parent_id }),
  );
  client.read_response(id)["data"].to_string()
}

struct HeldChildLane {
  _daemon: Daemon,
  _dir: tempfile::TempDir,
  client: Client,
  parent_id: String,
  child_id: String,
}

fn spawn_held_child_lane() -> HeldChildLane {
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
  let parent = create_parent(&mut client, dir.path(), &parent_script, &child_script, "c1");
  let parent_id = parent["activeSessionId"]
    .as_str()
    .expect("parent active session id")
    .to_string();

  run_turn(&mut client, &parent_id, "spawn the kid", "t1");
  let spawned: Value =
    serde_json::from_str(&await_receipt(&spawn_receipt)).expect("spawn receipt json");
  let child_id = spawned["rlm_child_id"]
    .as_str()
    .expect("child id")
    .to_string();
  assert!(
    !spawn_error.exists(),
    "the spawn cell failed: {}",
    std::fs::read_to_string(&spawn_error).unwrap_or_default()
  );
  HeldChildLane {
    _daemon: daemon,
    _dir: dir,
    client,
    parent_id,
    child_id,
  }
}

#[test]
fn headless_completion_waits_for_rlm_quiescence() {
  let mut lane = spawn_held_child_lane();

  lane.client.send_command(
    "w1",
    &json!({
        "type": "wait_for_headless_completion",
        "activeSessionId": lane.parent_id,
        "waitForRlmQuiescence": true,
    }),
  );
  let completion = lane.client.read_response("w1");
  assert_eq!(
    completion["success"], true,
    "wait_for_headless_completion failed: {completion}"
  );

  let messages = messages_text(&mut lane.client, "m1", &lane.parent_id);
  assert!(
    messages.contains("notice seen"),
    "the barrier answered before the terminal-notice turn drained"
  );
  let rows = rlm_children_rows(&mut lane.client, "g1", &lane.parent_id);
  let child_row = rows
    .iter()
    .find(|row| row["id"] == json!(lane.child_id))
    .expect("the spawned child's roster row");
  assert_eq!(
    child_row["status"], "done",
    "the barrier answered while the child was still running"
  );
}

#[test]
fn wait_for_idle_waits_for_rlm_quiescence() {
  let mut lane = spawn_held_child_lane();
  lane.client.send_command(
    "w1",
    &json!({
        "type": "wait_for_idle",
        "activeSessionId": lane.parent_id,
        "waitForRlmQuiescence": true,
    }),
  );
  let idle = lane.client.read_response("w1");
  assert_eq!(idle["success"], true, "wait_for_idle failed: {idle}");
  let rows = rlm_children_rows(&mut lane.client, "g1", &lane.parent_id);
  let child_row = rows
    .iter()
    .find(|row| row["id"] == json!(lane.child_id))
    .expect("the spawned child's roster row");
  assert_eq!(
    child_row["status"], "done",
    "wait_for_idle answered while the child was still running"
  );
}

#[test]
fn headless_completion_holds_through_the_settle_window() {
  let mut lane = spawn_held_child_lane();

  let deadline = Instant::now() + Duration::from_secs(30);
  loop {
    let rows = rlm_children_rows(&mut lane.client, "g1", &lane.parent_id);
    let row = rows
      .iter()
      .find(|row| row["id"] == json!(lane.child_id))
      .expect("the spawned child's roster row");
    if row["status"] != "running" {
      break;
    }
    assert!(
      Instant::now() < deadline,
      "the child never reached a terminal roster status"
    );
    std::thread::sleep(Duration::from_millis(5));
  }
  lane.client.send_command(
    "w1",
    &json!({
        "type": "wait_for_headless_completion",
        "activeSessionId": lane.parent_id,
        "waitForRlmQuiescence": true,
    }),
  );
  let completion = lane.client.read_response("w1");
  assert_eq!(
    completion["success"], true,
    "wait_for_headless_completion failed: {completion}"
  );
  let messages = messages_text(&mut lane.client, "m1", &lane.parent_id);
  assert!(
    messages.contains("notice seen"),
    "the barrier answered inside the settle window, before the terminal-notice turn drained"
  );
}
