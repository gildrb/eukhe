use super::*;
use crate::interactive::{InteractiveOptions, ModelSelection, SessionSelection};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::json;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixListener;
use std::time::{Duration, Instant};

#[path = "../../../tests/empty_session/snapshot.rs"]
mod snapshot;
#[path = "../../../tests/supervisor_wire/mod.rs"]
mod supervisor_wire;

fn sender<T>() -> mpsc::UnboundedSender<T> {
  mpsc::unbounded_channel().0
}

fn options(socket: std::path::PathBuf, cwd: std::path::PathBuf) -> InteractiveOptions {
  InteractiveOptions {
    budget: None,
    models: None,
    socket_path: socket,
    cwd,
    session_dir: None,
    script_path: None,
    model_selection: ModelSelection::default(),
    model_catalog: Vec::new(),
    model_configured_providers: std::collections::HashSet::default(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: SessionSelection::Attach("s1".to_string()),
    initial_message: None,
    show_images: true,
    screen_mode: crate::screen_mode::ScreenMode::Inline,
    layout: crate::studio::Layout::Terminal,
    theme: "forge".to_string(),
    code_block_indent: "  ".to_string(),
    tree_filter_mode: String::new(),
    branch_summary_skip_prompt: false,
    version: "0.0.0".to_string(),
    client_auth: None,
    provider_auth: None,
    keybindings: crate::keybindings::KeybindingsManager::new(),
    session_rlm_depth: None,
    prompt_stash: std::sync::Arc::default(),
    session_has_children: false,
    restore_dock_focus: false,
    client_settings: None,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  }
}

fn serve(listener: &UnixListener) -> Result<(), String> {
  let (stream, _) = listener.accept().expect("accept test client");
  // A broken close must fail this fixture visibly, not strand a join for
  // the test runner's ten-minute timeout.
  stream
    .set_read_timeout(Some(Duration::from_secs(2)))
    .expect("bounded mock reads");
  stream
    .set_write_timeout(Some(Duration::from_secs(2)))
    .expect("bounded mock writes");
  let mut writer = stream.try_clone().expect("clone test socket");
  supervisor_wire::write_json(&mut writer, &supervisor_wire::hello(json!([])));
  for line in BufReader::new(stream).lines() {
    let line = line.map_err(|error| format!("navigation mock awaiting command/EOF: {error}"))?;
    let request: Value = serde_json::from_str(&line)
      .map_err(|error| format!("navigation mock command decode: {error}"))?;
    let id = request["id"]
      .as_str()
      .ok_or("navigation command id missing")?;
    let kind = request["command"]["type"]
      .as_str()
      .ok_or("navigation command type missing")?;
    let data = if kind == "attach" {
      snapshot::Snapshot::from("navigation fixture").data()
    } else {
      json!({})
    };
    supervisor_wire::write_json(
      &mut writer,
      &json!({
        "type": "response", "id": id, "command": kind, "success": true, "data": data,
      }),
    );
  }
  Ok(())
}

fn roster(count: usize) -> Vec<Value> {
  (0..count)
    .map(|index| {
      json!({
        "agentId": format!("agent-{index}"),
        "status": "running",
        "summary": {
          "sessionId": format!("child-{index}"),
          "activeSessionId": format!("live-{index}"),
          "sessionName": format!("worker-{index}"),
          "runtimeKind": "subagent",
          "parentActiveSessionId": "s1",
          "parentSessionId": "sess-1",
          "rlmDepth": 1,
          "isStreaming": true,
          "currentTool": {"name": "original-tool"},
        },
      })
    })
    .collect()
}

/// The measured region is input dispatch plus the loop's post-input dock
/// sync, not connection setup or feed construction. The generation guard
/// catches the original per-key family rebuild without a flaky time limit.
#[tokio::test]
async fn navigation_keeps_feed_work_out_of_input_and_applies_latest_roster() {
  let dir = tempfile::TempDir::new().expect("isolated session directory");
  let socket = dir.path().join("navigation.sock");
  let listener = UnixListener::bind(&socket).expect("bind test socket");
  let server = std::thread::spawn(move || serve(&listener));
  let (client, _events) = eukhe_client::daemon_client::DaemonClient::connect(&socket)
    .await
    .expect("connect test client");
  let close = client.clone();
  let options = options(socket, dir.path().to_path_buf());
  let mut session = SessionUi::open(
    client,
    &options,
    sender(),
    sender(),
    sender(),
    sender(),
    sender(),
    sender(),
    ActivityUpdates {
      heartbeats: sender(),
      bash: sender(),
      factory: sender(),
      workflows: sender(),
      commands: sender(),
      chat_view: sender(),
      memory_tree: sender(),
      agent_messages: sender(),
      dictation: sender(),
    },
  )
  .await
  .expect("open test session");
  let mut view = AgentView::new(crate::theme::Theme::builtin(
    "forge",
    crate::theme::ColorMode::TrueColor,
  ));
  session.roster = roster(256);
  session.bash_activities = json!({"activities": (0..512).map(|index| json!({
    "id": format!("history-{index}"), "command": "x".repeat(2048),
    "status": "finished", "exitCode": 0,
  })).collect::<Vec<_>>()});
  session.update_subagent_summary(&mut view);
  assert_eq!(view.agents_panel.agents.len(), 256);
  let generation = session.family_generation;
  let panel_rows = view.agents_panel.agents.as_ptr();
  let mut running = true;
  let keys = [
    KeyEvent::new(KeyCode::Char('a'), KeyModifiers::ALT),
    KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
    KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
    KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
    KeyEvent::new(KeyCode::Up, KeyModifiers::NONE),
  ];
  let start = Instant::now();
  for _ in 0..8 {
    for key in keys {
      session
        .handle_key(key, &mut view, &mut running)
        .await
        .expect("navigate dock");
      session.sync_activity_dock_focus(&mut view);
    }
  }
  let elapsed = start.elapsed();
  eprintln!(
    "agent-panel input: 256 agents, 512 finished shells, 40 keys, {} us total, {} ns/key",
    elapsed.as_micros(),
    elapsed.as_nanos() / 40
  );
  assert_eq!(
    session.family_generation, generation,
    "navigation must not rebuild unchanged feeds"
  );
  assert_eq!(
    view.agents_panel.agents.as_ptr(),
    panel_rows,
    "navigation must retain the derived panel"
  );
  assert!(!session.subagents_focused, "Up returns to the composer");

  let mut updated = roster(1).pop().expect("one updated agent");
  updated["summary"]["currentTool"]["name"] = json!("latest-tool");
  session.apply_client_event(
    eukhe_client::daemon_client::DaemonClientEvent::RosterUpdate {
      changed: vec![updated],
      removed: Vec::new(),
      resync: false,
    },
    &mut view,
  );
  assert_eq!(
    view.agents_panel.agents[0]
      .tool
      .as_ref()
      .map(|tool| tool.name.as_str()),
    Some("latest-tool")
  );
  assert_ne!(
    session.family_generation, generation,
    "authoritative feed invalidates derived state"
  );
  let generation = session.family_generation;
  eprintln!("agent-panel navigation: latest roster applied; opening agents panel");
  session.focus_subagents_summary(&DockFocusSource::Shortcut, &mut view);
  let left = KeyEvent::new(KeyCode::Left, KeyModifiers::NONE);
  session
    .handle_key(left, &mut view, &mut running)
    .await
    .expect("open agents panel");
  session.sync_activity_dock_focus(&mut view);
  assert!(
    session.open_agents_view && session.exit_requested,
    "Left hands off to the agents view"
  );
  assert_eq!(
    session
      .scoped_agents_view
      .as_ref()
      .and_then(|scope| scope.session_id.as_deref()),
    Some("sess-1")
  );
  assert_eq!(
    session.family_generation, generation,
    "agents handoff does not rebuild feeds"
  );
  eprintln!("agent-panel navigation: assertions passed; awaiting mock transport shutdown");
  drop(session);
  close.close();
  // close() publishes cancellation. A synchronous join here would block
  // this current-thread runtime before its writer can consume that signal.
  tokio::task::spawn_blocking(move || server.join())
    .await
    .expect("join task completes")
    .expect("test server thread exits")
    .expect("mock receives EOF without a read/write deadline failure");
  eprintln!("agent-panel navigation: mock transport closed");
}
