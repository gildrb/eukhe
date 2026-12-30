#![cfg(unix)]
#![allow(clippy::large_futures)]

mod commands;
mod headless;
mod supervisor_wire;
use supervisor_wire::write_json;

use std::os::unix::net::UnixListener;
use std::path::PathBuf;

mod settled;
#[path = "empty_session/snapshot.rs"]
mod snapshot;
use snapshot::Snapshot;

use eukhe_tui::interactive::{
  run_interactive, HeadlessPlan, HeadlessStep, InteractiveOptions, SessionSelection, UiMode,
};
use serde_json::{json, Value};

fn child(id: &str, name: &str) -> Value {
  json!({
      "sessionId": id,
      "activeSessionId": format!("{id}-live"),
      "sessionName": name,
      "runtimeKind": "subagent",
      "rlmChildId": format!("sub-{id}"),
      "rlmDepth": 1,
      "parentActiveSessionId": "s1",
      "parentSessionId": "sess-1",
  })
}

fn roster() -> Value {
  let mut busy = child("c1", "worker-1");
  busy["sessionFile"] = json!("/sessions/c1");
  busy["isStreaming"] = json!(true);
  busy["model"] = json!("local/local");
  busy["admission"] = json!("generating");
  busy["note"] = json!("triaged the flaky test");
  json!([
      {
          "agentId": "s1",
          "status": "idle",
          "summary": {
              "sessionId": "sess-1",
              "activeSessionId": "s1",
              "sessionName": "lead",
              "runtimeKind": "top-level",
          },
      },
      { "agentId": "c1", "status": "running", "summary": busy },
      { "agentId": "c2", "status": "idle", "summary": child("c2", "worker-2") },
  ])
}

fn serve(listener: &UnixListener) -> Vec<Value> {
  let (stream, _) = listener.accept().expect("accept");
  let mut writer = stream.try_clone().expect("clone mock socket");
  write_json(&mut writer, &supervisor_wire::hello(json!([])));
  let mut prompts = Vec::new();
  for request in commands::read(stream) {
    let (id, command_type, command) = request.parts();
    let data = match command_type {
      "attach" => attach_data(),
      "roster_subscribe" => json!({ "roster": roster() }),
      _ => json!({}),
    };
    if command_type == "prompt" {
      prompts.push(command.clone());
    }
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
  }
  prompts
}

fn attach_data() -> Value {
  let mut data = Snapshot {
    model: json!("faux-1"),
    messages: &settled::messages(),
    ..Snapshot::from("lead")
  }
  .data();
  data["snapshot"]["state"]["sessionFile"] = json!("/sessions/sess-1");
  data
}

fn options(socket: PathBuf) -> InteractiveOptions {
  InteractiveOptions {
    session: SessionSelection::Attach("s1".to_string()),
    ..headless::options(socket)
  }
}

#[test]
fn at_name_talks_to_an_agent_and_agents_lists_the_family() {
  std::env::remove_var("TMUX");
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("tui.sock");
  let listener = UnixListener::bind(&socket).expect("bind mock socket");
  let handle = std::thread::spawn(move || serve(&listener));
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
      HeadlessStep::Submit("@worker-1 check the tests".to_string()),
      wait("you -> worker-1: check the tests"),
      HeadlessStep::Submit("/agents".to_string()),
      wait("agents: 2 (1 running)"),
      wait("|- worker-1  running (generating)  depth 1  local  triaged the flaky test"),
      wait("`- worker-2  idle                  depth 1  -"),
      HeadlessStep::Submit("@nobody hello".to_string()),
      wait("Error: No agent named @nobody in this session (/agents lists them)"),
      wait("@nobody hello"),
    ],
    width: 200,
    height: 40,
  };
  let frames = runtime
    .block_on(run_interactive(options(socket), UiMode::Headless(plan)))
    .expect("interactive run")
    .frames;
  let prompts = handle.join().expect("mock supervisor finished");
  assert!(
    frames
      .iter()
      .all(|frame| !frame.contains("timed out waiting")),
    "every render condition held:\n{}",
    frames.join("\n---frame---\n")
  );
  assert_eq!(
    prompts,
    vec![json!({
        "type": "prompt",
        "activeSessionId": "c1-live",
        "expectedSessionId": "c1",
        "expectedSessionFile": "/sessions/c1",
        "message": "check the tests",
        "streamingBehavior": "steer",
        "replyTo": "s1",
        "replyToSessionId": "sess-1",
        "replyToSessionFile": "/sessions/sess-1",
    })]
  );
}
