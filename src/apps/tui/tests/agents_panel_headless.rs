#![cfg(unix)]
#![allow(clippy::large_futures)]

mod commands;
mod headless;
mod supervisor_wire;
use supervisor_wire::write_json;

use std::os::unix::net::UnixListener;
use std::path::PathBuf;

use anyhow::Context;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
mod settled;
#[path = "empty_session/snapshot.rs"]
mod snapshot;
use snapshot::Snapshot;

use eukhe_tui::interactive::{
  run_interactive, HeadlessPlan, HeadlessStep, InteractiveOptions, SessionSelection, UiMode,
};
use serde_json::{json, Value};

#[path = "agents_panel/navigation.rs"]
mod navigation;

const ALT_LABEL: &str = if cfg!(target_os = "macos") {
  "Option"
} else {
  "Alt"
};

fn worker(running: bool) -> Value {
  let mut summary = json!({
      "sessionId": "c1",
      "activeSessionId": "c1-live",
      "sessionName": "worker-1",
      "runtimeKind": "subagent",
      "rlmChildId": "sub-c1",
      "rlmDepth": 1,
      "parentActiveSessionId": "s1",
      "parentSessionId": "sess-1",
      "model": { "id": "local/qwen3.8-27b" },
      "thinkingLevel": "high",
      "usage": { "cost": 0.25 },
      "contextUsage": { "tokens": 64_000, "contextWindow": 128_000, "percent": 50.0 },
      "treeRole": "root",
      "treeScope": ["crates/eukhe-tui"],
      "treePath": "",
  });
  if running {
    summary["isStreaming"] = json!(true);
    summary["isRunningTools"] = json!(true);
    summary["currentTool"] = json!({ "name": "bash" });
  } else {
    summary["treeStatus"] = json!("finished");
  }
  json!({
      "agentId": "c1",
      "status": if running { "running" } else { "idle" },
      "summary": summary,
  })
}

fn leaf() -> Value {
  json!({
      "agentId": "c9",
      "status": "idle",
      "summary": {
          "sessionId": "c9",
          "activeSessionId": "c9-live",
          "sessionName": "leaf-1",
          "runtimeKind": "subagent",
          "rlmChildId": "sub-c9",
          "rlmDepth": 2,
          "parentActiveSessionId": "c1-live",
          "parentSessionId": "c1",
          "treeRole": "left",
          "treeScope": ["crates/eukhe-tui/src"],
          "treePath": "L",
          "treeStatus": "finished",
      },
  })
}

fn roster(children: impl IntoIterator<Item = Value>) -> Value {
  let mut rows = vec![json!({
      "agentId": "s1",
      "status": "idle",
      "summary": {
          "sessionId": "sess-1",
          "activeSessionId": "s1",
          "sessionName": "lead",
          "runtimeKind": "top-level",
      },
  })];
  rows.extend(children);
  Value::Array(rows)
}

fn helper(n: u32) -> Value {
  let mut row = worker(true);
  row["agentId"] = json!(format!("c{n}"));
  row["summary"]["sessionId"] = json!(format!("c{n}"));
  row["summary"]["activeSessionId"] = json!(format!("c{n}-live"));
  row["summary"]["sessionName"] = json!(format!("worker-{n}"));
  row["summary"]["rlmChildId"] = json!(format!("sub-c{n}"));
  row
}

fn serve(listener: &UnixListener, roster: &Value) {
  let (stream, _) = listener.accept().expect("accept");
  let mut writer = stream.try_clone().expect("clone mock socket");
  write_json(&mut writer, &supervisor_wire::hello(json!([])));
  for request in commands::read(stream) {
    let (id, command_type, command) = request.parts();
    let data = match command_type {
      "attach" => attach_data(),
      "roster_subscribe" => json!({ "roster": roster }),
      _ => json!({}),
    };
    write_json(
      &mut writer,
      &json!({
          "type": "response",
          "id": id,
          "command": command_type,
          "success": true,
          "data": data,
      }),
    );
    if command_type == "prompt" && command["activeSessionId"] == "c1-live" {
      write_json(
        &mut writer,
        &json!({ "type": "roster_update", "changed": [worker(false)], "removed": [] }),
      );
    }
  }
}

fn attach_data() -> Value {
  Snapshot {
    model: json!("faux-1"),
    messages: &settled::messages(),
    ..Snapshot::from("lead")
  }
  .data()
}

fn options(socket: PathBuf) -> InteractiveOptions {
  InteractiveOptions {
    session: SessionSelection::Attach("s1".to_string()),
    ..headless::options(socket)
  }
}

#[test]
fn a_running_subagent_shows_in_the_block_until_it_stops() {
  std::env::remove_var("TMUX");
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("tui.sock");
  let listener = UnixListener::bind(&socket).expect("bind mock socket");
  let handle = std::thread::spawn(move || serve(&listener, &roster([worker(true), leaf()])));
  let runtime = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  let wait = |needle: &str| HeadlessStep::WaitRender {
    needle: needle.to_string(),
    timeout_ms: 10_000,
  };
  let plan = HeadlessPlan {
    steps: vec![
      wait("settled answer"),
      wait("1 agent (1 settled)"),
      wait("`- worker-1  root  crates/eukhe-tui  qwen3.8-27b:high  Executing - "),
      wait("-> bash  ctx 64k/128k 50%  $0.25"),
      wait("   `- leaf-1  L  crates/eukhe-tui/src  -  finished"),
      HeadlessStep::Submit("@worker-1 wrap up".to_string()),
      wait("you -> worker-1: wrap up"),
      HeadlessStep::WaitGone {
        needle: "1 agent (1 settled)".to_string(),
        timeout_ms: 10_000,
      },
    ],
    width: 160,
    height: 40,
  };
  let frames = runtime
    .block_on(run_interactive(options(socket), UiMode::Headless(plan)))
    .expect("interactive run")
    .frames;
  handle.join().expect("mock supervisor finished");
  assert!(
    frames
      .iter()
      .all(|frame| !frame.contains("timed out waiting")),
    "every render condition held:\n{}",
    frames.join("\n---frame---\n")
  );
  let last = frames.last().expect("a frame");
  assert!(
    !last.contains("worker-1  root") && !last.contains("leaf-1  L"),
    "the block is gone once nothing runs:\n{last}"
  );
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> HeadlessStep {
  HeadlessStep::Key(KeyEvent::new(code, modifiers))
}

#[test]
fn the_collapsed_block_names_keys_that_expand_it() {
  std::env::remove_var("TMUX");
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("tui.sock");
  let listener = UnixListener::bind(&socket).expect("bind mock socket");
  let handle = std::thread::spawn(move || {
    serve(
      &listener,
      &roster([worker(true), helper(2), helper(3), helper(4), helper(5)]),
    );
  });
  let runtime = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  let wait = |needle: &str| HeadlessStep::WaitRender {
    needle: needle.to_string(),
    timeout_ms: 10_000,
  };
  let collapsed_from_editor = format!("... 2 more ({ALT_LABEL}+A, Space: expand)");
  let plan = HeadlessPlan {
    steps: vec![
      wait("5 agents"),
      wait(&collapsed_from_editor),
      key(KeyCode::Char('h'), KeyModifiers::NONE),
      key(KeyCode::Char(' '), KeyModifiers::NONE),
      key(KeyCode::Char('i'), KeyModifiers::NONE),
      wait("> h i"),
      wait(&collapsed_from_editor),
      key(KeyCode::Char('a'), KeyModifiers::ALT),
      wait("... 2 more (Space: expand)"),
      key(KeyCode::Char(' '), KeyModifiers::NONE),
      HeadlessStep::WaitGone {
        needle: "2 more".to_string(),
        timeout_ms: 10_000,
      },
      wait("worker-5"),
    ],
    width: 160,
    height: 40,
  };
  let frames = runtime
    .block_on(run_interactive(options(socket), UiMode::Headless(plan)))
    .expect("interactive run")
    .frames;
  handle.join().expect("mock supervisor finished");
  assert!(
    frames
      .iter()
      .all(|frame| !frame.contains("timed out waiting")),
    "every render condition held:\n{}",
    frames.join("\n---frame---\n")
  );
}

fn serve_pending_heartbeats(listener: &UnixListener) -> std::io::Result<()> {
  let (stream, _) = listener.accept()?;
  stream.set_read_timeout(Some(std::time::Duration::from_secs(2)))?;
  let mut writer = stream.try_clone()?;
  write_json(&mut writer, &supervisor_wire::hello(json!([])));
  let mut queued = helper(4);
  queued["queuedChild"] = json!(true);
  queued["summary"]["isStreaming"] = json!(false);
  queued["summary"]["isRunningTools"] = json!(false);
  queued["summary"]["currentTool"] = Value::Null;
  let agents = roster([worker(true), helper(2), helper(3), queued]);
  let mut pending = None;
  for request in commands::read(stream) {
    let (id, kind, command) = request.parts();
    let data = match kind {
      "attach" => attach_data(),
      "roster_subscribe" => json!({"roster": agents}),
      "heartbeats_list" => {
        pending = Some(id.to_owned());
        continue;
      }
      "prompt" if command["activeSessionId"] == "c1-live" => {
        if let Some(request_id) = pending.take() {
          supervisor_wire::respond(
            &mut writer,
            &request_id,
            "heartbeats_list",
            &json!({"heartbeats": []}),
          );
        }
        let mut latest = worker(true);
        latest["summary"]["currentTool"]["name"] = json!("after-escape");
        write_json(
          &mut writer,
          &json!({"type": "roster_update", "changed": [latest], "removed": []}),
        );
        json!({})
      }
      _ => json!({}),
    };
    supervisor_wire::respond(&mut writer, id, kind, &data);
  }
  Ok(())
}

#[tokio::test]
async fn agents_expand_and_escape_before_the_heartbeat_catalog_arrives() -> anyhow::Result<()> {
  let dir = tempfile::TempDir::new()?;
  let socket = dir.path().join("tui.sock");
  let listener = UnixListener::bind(&socket)?;
  let server = tokio::task::spawn_blocking(move || serve_pending_heartbeats(&listener));
  let focused = "agents view - Space: expand";
  let wait = |needle: &str| HeadlessStep::WaitRender {
    needle: needle.to_string(),
    timeout_ms: 500,
  };
  let plan = HeadlessPlan {
    steps: vec![
      wait("4 agents"),
      key(KeyCode::Char('a'), KeyModifiers::ALT),
      wait(focused),
      key(KeyCode::Char(' '), KeyModifiers::NONE),
      wait("Child queued"),
      key(KeyCode::Esc, KeyModifiers::NONE),
      HeadlessStep::WaitGone {
        needle: focused.to_string(),
        timeout_ms: 500,
      },
      HeadlessStep::Submit("@worker-1 status".to_string()),
      wait("-> after-escape"),
    ],
    width: 160,
    height: 40,
  };
  let run = tokio::time::timeout(
    std::time::Duration::from_secs(1),
    run_interactive(options(socket), UiMode::Headless(plan)),
  )
  .await
  .context("agents blocked on the unrelated heartbeat catalog")??;
  server.await??;
  let frames = run.frames;
  let expanded = frames
    .iter()
    .find(|frame| frame.contains(focused) && frame.contains("Child queued"))
    .with_context(|| format!("no expanded agents frame: {frames:#?}"))?;
  assert!(expanded.contains("3 active  1 queued"), "{expanded}");
  for (name, state) in [("worker-1", "Executing"), ("worker-4", "Child queued")] {
    assert!(
      expanded
        .lines()
        .any(|line| line.contains(name) && line.contains(state)),
      "expected {name} to show {state}: {expanded}"
    );
  }
  assert!(frames
    .iter()
    .all(|frame| !frame.contains("timed out waiting")));
  assert!(frames
    .last()
    .is_some_and(|frame| frame.contains("-> after-escape") && !frame.contains(focused)));
  Ok(())
}
