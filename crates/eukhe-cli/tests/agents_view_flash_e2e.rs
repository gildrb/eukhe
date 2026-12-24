#![allow(
  clippy::large_futures,
  clippy::too_many_lines,
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eukhe_daemon::rlm_ledger::{RlmSpawnInput, RlmSpawnLedger};
use eukhe_tui::agents_view::{AgentsHeadlessPlan, AgentsStep, AgentsViewOptions, AgentsViewUiMode};
use serde_json::{json, Value};

#[path = "support/eukhe.rs"]
mod eukhe;
#[path = "../../eukhe-daemon/tests/support/process.rs"]
mod process;
#[path = "support/supervisor.rs"]
mod supervisor;
use supervisor::spawn_supervisor;

#[path = "support/durable_store.rs"]
mod durable_store;
#[path = "support/legacy_fixture.rs"]
mod legacy_fixture;

use durable_store::legacy_storage;
use legacy_fixture::write_fixture;

struct Client {
  reader: BufReader<UnixStream>,
  writer: UnixStream,
  roster_updates: Vec<Value>,
}

impl Client {
  fn connect(socket: &Path) -> Client {
    let stream = eukhe_types::platform::transport::connect_std(socket).expect("connect");
    let writer = stream.try_clone().expect("clone");
    let mut client = Client {
      reader: BufReader::new(stream),
      writer,
      roster_updates: Vec::new(),
    };
    let hello = client.read_line();
    assert_eq!(hello["type"], "daemon_hello");
    client
  }

  fn read_line(&mut self) -> Value {
    let mut line = String::new();
    let deadline = Instant::now() + Duration::from_mins(1);
    self
      .reader
      .get_mut()
      .set_read_timeout(Some(Duration::from_millis(100)))
      .expect("set timeout");
    loop {
      match self.reader.read_line(&mut line) {
        Ok(0) => panic!("supervisor closed the connection"),
        Ok(_) if line.trim().is_empty() => line.clear(),
        Ok(_) => return serde_json::from_str(line.trim()).expect("parse line"),
        Err(error) => {
          assert!(Instant::now() < deadline, "timed out reading: {error}");
        }
      }
    }
  }

  fn try_read_line(&mut self) -> Option<Value> {
    let mut line = String::new();
    self
      .reader
      .get_mut()
      .set_read_timeout(Some(Duration::from_millis(100)))
      .expect("set timeout");
    loop {
      line.clear();
      match self.reader.read_line(&mut line) {
        Ok(0) => panic!("supervisor closed the connection"),
        Ok(_) if line.trim().is_empty() => {}
        Ok(_) => return serde_json::from_str(line.trim()).ok(),
        Err(_) => return None,
      }
    }
  }

  fn send_command(&mut self, id: &str, command: &Value) {
    let envelope = json!({
        "type": "command",
        "id": id,
        "protocol": { "name": "eukhe.daemon", "version": 7 },
        "command": command,
    });
    let mut line = serde_json::to_string(&envelope).expect("serialize");
    line.push('\n');
    self
      .writer
      .write_all(line.as_bytes())
      .unwrap_or_else(|error| panic!("write command {id}: {error}"));
  }

  fn request(&mut self, id: &str) -> Value {
    loop {
      let line = self.read_line();
      if line["type"] == "roster_update" {
        self.roster_updates.push(line);
        continue;
      }
      if line["type"] == "session_list_item" || line["type"] == "session_list_progress" {
        continue;
      }
      if line.get("id").and_then(Value::as_str) == Some(id) {
        return line;
      }
    }
  }

  fn drain_roster_pushes(&mut self, quiet: Duration) {
    self.roster_updates.clear();
    let mut last_line = Instant::now();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
      if self.try_read_line().is_some() {
        last_line = Instant::now();
      } else if last_line.elapsed() >= quiet {
        return;
      }
    }
  }
}

fn family_rows(roster: &[Value], parent_file: &Path, child_prefix: &str) -> usize {
  roster
    .iter()
    .filter(|entry| {
      entry["summary"]["rlmChildId"]
        .as_str()
        .is_some_and(|id| id.starts_with(child_prefix))
        || is_parent_row(entry, parent_file)
    })
    .count()
}

fn is_parent_row(entry: &Value, parent_file: &Path) -> bool {
  entry["summary"]["sessionFile"].as_str() == Some(&legacy_storage(parent_file).to_string_lossy())
}

fn roster_of(response: &Value) -> Vec<Value> {
  response["data"]["roster"]
    .as_array()
    .cloned()
    .unwrap_or_default()
}

fn first_frame(frames: &[String]) -> String {
  frames
    .first()
    .cloned()
    .unwrap_or_else(|| panic!("no frame rendered"))
}

fn frame_of(frames: &[String], marker: &str) -> String {
  frames
    .iter()
    .rev()
    .find(|frame| frame.contains(marker))
    .unwrap_or_else(|| {
      panic!(
        "no frame shows {marker:?}; frames:\n{}",
        frames.join("\n---frame---\n")
      )
    })
    .clone()
}

fn view_options(socket: &Path, session_dir: &Path) -> AgentsViewOptions {
  AgentsViewOptions {
    socket_path: socket.to_path_buf(),
    cwd: PathBuf::from("/tmp"),
    session_dir: Some(session_dir.to_path_buf()),
    theme: eukhe_tui::theme::Theme::builtin("forge", eukhe_tui::theme::ColorMode::TrueColor),
    version: "0.0.0".to_string(),
    anchor_session_id: None,
    return_active_session_id: None,
    scope: None,
    query: None,
    expanded_ancestors: Vec::new(),
    selected_row_identity: None,
    selected_key: None,
    status_message: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
    show_hardware_cursor: false,
    screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
    incident_notice_state: None,
    create_config: serde_json::json!({}),
  }
}

const DEAD_CHILDREN: usize = 300;

#[tokio::test]
async fn the_first_agents_view_render_is_clean_behind_hundreds_of_dead_subagents() {
  let dir = tempfile::Builder::new()
    .tempdir_in("/tmp")
    .expect("temp dir");
  let root = dir.path().canonicalize().expect("canonical temp dir");
  let agent_dir = root.join("agent");
  let sessions_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).expect("session dir");

  std::fs::write(
    agent_dir.join("models.json"),
    json!({
        "providers": {
            "battery": {
                "api": "openai-completions",
                "baseUrl": "http://127.0.0.1:9/v1",
                "apiKey": "sk-battery",
                "models": [
                    {
                        "id": "mock-1",
                        "name": "Mock 1",
                        "api": "openai-completions",
                        "reasoning": true,
                        "contextWindow": 128_000,
                        "maxTokens": 4096
                    }
                ]
            }
        }
    })
    .to_string(),
  )
  .expect("write models.json");

  let parent_file = write_fixture(
    &sessions_dir,
    "flash-parent",
    "flash parent",
    None,
    Some(0),
    &[("run the fleet drill", "the drill ran")],
  );
  let artifacts_dir = agent_dir.join("session-artifacts").join("flash-parent");
  let ledger = RlmSpawnLedger::new(&agent_dir, &sessions_dir, |_| {});
  for index in 0..DEAD_CHILDREN {
    let child_dir = artifacts_dir.join(format!("sub-{index}"));
    std::fs::create_dir_all(&child_dir).expect("child dir");
    let child_file = write_fixture(
      &child_dir,
      &format!("flash-child-{index:03}"),
      &format!("flash worker {index:03}"),
      Some(&parent_file),
      Some(1),
      &[("do the work", "work complete")],
    );
    ledger
      .append_spawn(&RlmSpawnInput {
        child_id: format!("sub-{index}"),
        parent: parent_file.to_string_lossy().to_string(),
        child: child_file.to_string_lossy().to_string(),
        depth: 1,
        name: format!("flash worker {index:03}"),
      })
      .expect("append spawn edge");
  }

  let supervisor = spawn_supervisor(&root);
  let mut client = Client::connect(&supervisor.0.socket);

  client.send_command("r0", &json!({ "type": "roster_subscribe" }));
  let before = client.request("r0");
  assert_eq!(before["success"], true, "roster_subscribe: {before}");
  assert_eq!(
    family_rows(&roster_of(&before), &parent_file, "sub-"),
    0,
    "an unregistered family never reaches the roster: {before}"
  );

  client.send_command(
    "c1",
    &json!({
        "type": "create",
        "sessionPath": parent_file.to_string_lossy(),
        "config": {
            "cwd": root.to_string_lossy(),
            "sessionDir": sessions_dir.to_string_lossy(),
            "provider": "battery",
            "model": "mock-1",
            "thinking": "low",
        },
    }),
  );
  let created = client.request("c1");
  assert_eq!(created["success"], true, "create failed: {created}");
  let active_id = created["data"]["activeSessionId"]
    .as_str()
    .or_else(|| created["data"]["id"].as_str())
    .expect("the active session id")
    .to_string();
  client.drain_roster_pushes(Duration::from_millis(500));
  client.send_command("r1", &json!({ "type": "roster_subscribe" }));
  let resident = client.request("r1");
  assert_eq!(
    family_rows(&roster_of(&resident), &parent_file, "sub-"),
    DEAD_CHILDREN + 1,
    "a resident root's own row plus its seeded family serves to subscribers: {resident}"
  );

  client.send_command(
    "k1",
    &json!({ "type": "kill", "activeSessionId": active_id }),
  );
  let killed = client.request("k1");
  assert_eq!(killed["success"], true, "kill failed: {killed}");
  client.drain_roster_pushes(Duration::from_millis(500));
  client.send_command("r2", &json!({ "type": "roster_subscribe" }));
  let departed = client.request("r2");
  let departed_roster = roster_of(&departed);
  let seeded_children = departed_roster
    .iter()
    .filter(|entry| {
      entry["summary"]["rlmChildId"]
        .as_str()
        .is_some_and(|id| id.starts_with("sub-"))
    })
    .count();
  assert_eq!(
    seeded_children, 0,
    "the departed family's seeded rows left the roster: {departed}"
  );
  let passivated_parent = departed_roster
    .iter()
    .find(|entry| is_parent_row(entry, &parent_file))
    .unwrap_or_else(|| {
      panic!("the stopped parent's row stays in the roster (passivated): {departed}")
    });
  assert_eq!(
    passivated_parent["status"], "inactive",
    "the stopped parent's row passivated: {passivated_parent}"
  );

  client.send_command(
    "s1",
    &json!({ "type": "list_saved_sessions", "cwd": root.to_string_lossy() }),
  );
  let saved = client.request("s1");
  assert_eq!(saved["success"], true, "list_saved_sessions: {saved}");
  let parent_path = legacy_storage(&parent_file).to_string_lossy().to_string();
  let children = saved["data"]["sessions"].as_array().map_or_default(|rows| {
    rows
      .iter()
      .filter(|row| row["parentSessionPath"].as_str() == Some(parent_path.as_str()))
      .count()
  });
  assert_eq!(children, DEAD_CHILDREN, "the dead rows stay resumable");

  let plan = AgentsHeadlessPlan {
    steps: vec![
      AgentsStep::WaitSettle { timeout_ms: 2_000 },
      AgentsStep::Key("alt+right".to_string()),
      AgentsStep::WaitSettle { timeout_ms: 500 },
    ],
    width: 120,
    height: 36,
  };
  let view = eukhe_tui::agents_view::run_agents_view(
    view_options(&supervisor.0.socket, &sessions_dir),
    AgentsViewUiMode::Headless(plan),
    None,
  )
  .await
  .expect("agents view run")
  .outcome;

  let first = first_frame(&view.frames);
  assert!(
    !first.contains("flash worker"),
    "the first render shows no dead family rows:\n{first}"
  );
  let settled = frame_of(&view.frames, "flash parent");
  assert!(
    settled.contains("300 subagents (0 running)"),
    "the settled frame carries the dead family behind the parent's ONE collapsed line:\n{settled}"
  );
  let expanded = frame_of(&view.frames, "flash worker 007");
  assert!(
    expanded.contains("- 300 subagents (0 running)"),
    "the expansion opens the parent's one group and flips its marker:\n{expanded}"
  );
}

#[tokio::test]
async fn a_stopped_session_stays_visible_in_the_view() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let sessions_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).expect("session dir");

  std::fs::write(
    agent_dir.join("models.json"),
    json!({
        "providers": {
            "battery": {
                "api": "openai-completions",
                "baseUrl": "http://127.0.0.1:9/v1",
                "apiKey": "sk-battery",
                "models": [
                    {
                        "id": "mock-1",
                        "name": "Mock 1",
                        "api": "openai-completions",
                        "reasoning": true,
                        "contextWindow": 128_000,
                        "maxTokens": 4096
                    }
                ]
            }
        }
    })
    .to_string(),
  )
  .expect("write models.json");

  let stopped_file = write_fixture(
    &sessions_dir,
    "kept-session",
    "kept session",
    None,
    Some(0),
    &[("run the drill", "the drill ran")],
  );

  let supervisor = spawn_supervisor(dir.path());
  let mut client = Client::connect(&supervisor.0.socket);

  client.send_command(
    "c1",
    &json!({
        "type": "create",
        "sessionPath": stopped_file.to_string_lossy(),
        "config": {
            "cwd": dir.path().to_string_lossy(),
            "sessionDir": sessions_dir.to_string_lossy(),
            "provider": "battery",
            "model": "mock-1",
            "thinking": "low",
        },
    }),
  );
  let created = client.request("c1");
  assert_eq!(created["success"], true, "create failed: {created}");
  let active_id = created["data"]["activeSessionId"]
    .as_str()
    .or_else(|| created["data"]["id"].as_str())
    .expect("the active session id")
    .to_string();
  client.drain_roster_pushes(Duration::from_millis(500));
  client.send_command(
    "k1",
    &json!({ "type": "kill", "activeSessionId": active_id }),
  );
  let killed = client.request("k1");
  assert_eq!(killed["success"], true, "kill failed: {killed}");
  client.drain_roster_pushes(Duration::from_millis(500));

  client.send_command("r1", &json!({ "type": "roster_subscribe" }));
  let roster = client.request("r1");
  assert_eq!(roster["success"], true, "roster_subscribe: {roster}");
  let entries = roster["data"]["roster"]
    .as_array()
    .cloned()
    .unwrap_or_default();
  let entry = entries
    .iter()
    .find(|entry| entry["summary"]["sessionName"] == json!("kept session"))
    .unwrap_or_else(|| {
      panic!("the stopped session's passivated row is in the snapshot: {entries:?}")
    });
  assert_eq!(
    entry["status"], "inactive",
    "the row is passivated: {entry}"
  );
  assert_eq!(
    entry["summary"]["lifecycle"], "live",
    "lifecycle stays live (TS passivation): {entry}"
  );

  let plan = AgentsHeadlessPlan {
    steps: vec![AgentsStep::WaitSettle { timeout_ms: 2_000 }],
    width: 120,
    height: 36,
  };
  let view = eukhe_tui::agents_view::run_agents_view(
    view_options(&supervisor.0.socket, &sessions_dir),
    AgentsViewUiMode::Headless(plan),
    None,
  )
  .await
  .expect("agents view run")
  .outcome;
  let first = first_frame(&view.frames);
  assert!(
    first.contains("kept session"),
    "the stopped session's row paints on the FIRST frame (TS keeps stopped rows visible):
{first}"
  );
  assert!(
    first.contains("Inactive"),
    "the stopped session renders in the Inactive section:
{first}"
  );
}
