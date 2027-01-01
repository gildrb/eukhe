#![allow(
  clippy::large_futures,
  clippy::too_many_lines,
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eukhe_types::daemon::DaemonCommand;
use serde_json::{json, Value};

#[path = "support/eukhe.rs"]
mod eukhe;
#[path = "../../../runtime/daemon/tests/support/process.rs"]
mod process;
use eukhe::{daemon_mode_args, eukhe_command, scrub_provider_keys};
use process::Daemon;

fn echo_fixture() -> PathBuf {
  PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    .join("../../runtime/daemon/tests/fixtures/mcp_echo_server.py")
    .canonicalize()
    .expect("echo fixture")
}

fn scripted_engine(dir: &Path) -> PathBuf {
  let script = dir.join("script.json");
  std::fs::write(
    &script,
    json!({ "engine": "faux", "responses": [] }).to_string(),
  )
  .expect("write script");
  script
}

fn held_engine(dir: &Path) -> PathBuf {
  let script = dir.join("script.json");
  std::fs::write(
    &script,
    json!({ "engine": "faux", "responses": [
            { "text": "a slow scripted turn", "delayMs": 20_000 },
        ] })
    .to_string(),
  )
  .expect("write script");
  script
}

struct Supervisor(Daemon);

impl Drop for Supervisor {
  fn drop(&mut self) {
    graceful_shutdown(&self.0.socket);
    let _ = std::fs::remove_file(&self.0.socket);
  }
}

fn graceful_shutdown(socket: &Path) {
  use std::io::{BufRead, BufReader};

  let Ok(stream) = eukhe_platform::transport::connect_std(socket) else {
    return;
  };
  let Ok(write_half) = stream.try_clone() else {
    return;
  };
  let mut reader = BufReader::new(stream);
  let mut writer = write_half;
  let mut hello = String::new();
  let _ = reader.read_line(&mut hello);
  let command = json!({
      "type": "command",
      "id": "test-shutdown",
      "protocol": { "name": "eukhe.daemon", "version": 7 },
      "command": { "type": "shutdown" },
  });
  let mut line = serde_json::to_string(&command).expect("serialize");
  line.push('\n');
  if writer.write_all(line.as_bytes()).is_err() {
    return;
  }
  let _ = writer.flush();
  let _ = reader
    .get_ref()
    .set_read_timeout(Some(Duration::from_secs(5)));
  let mut response = String::new();
  let _ = reader.read_line(&mut response);
}

fn spawn_supervisor(dir: &Path) -> Supervisor {
  let socket = dir.join("daemon.sock");
  let agent_dir = dir.join("agent");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  std::fs::write(
    agent_dir.join("settings.json"),
    json!({
        "mcpServers": {
            "fixture-echo": {
                "type": "stdio",
                "command": "python3",
                "args": [echo_fixture().display().to_string()],
            }
        }
    })
    .to_string(),
  )
  .expect("write settings");
  let mut command = eukhe_command();
  daemon_mode_args(&mut command, &socket, &agent_dir)
    .env("EUKHE_KERNEL_DIR", dir.join("kernel"))
    .env("EUKHE_OFFLINE", "1");
  scrub_provider_keys(&mut command);
  Supervisor(Daemon::spawn_bound(
    &mut command,
    &socket,
    Duration::from_secs(15),
  ))
}

fn headless_options(socket: &Path, dir: &Path) -> eukhe_tui::interactive::InteractiveOptions {
  eukhe_tui::interactive::InteractiveOptions {
    budget: None,
    models: None,
    socket_path: socket.to_path_buf(),
    cwd: dir.to_path_buf(),
    session_dir: Some(dir.join("agent").join("sessions")),
    script_path: Some(scripted_engine(dir)),
    model_selection: eukhe_tui::interactive::ModelSelection::default(),
    model_catalog: Vec::new(),
    model_configured_providers: std::collections::HashSet::default(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: eukhe_tui::interactive::SessionSelection::New,
    show_images: true,
    screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
    layout: eukhe_tui::studio::Layout::Terminal,
    client_settings: None,
    initial_message: None,
    theme: "forge".to_string(),
    code_block_indent: "  ".to_string(),
    tree_filter_mode: String::new(),
    branch_summary_skip_prompt: false,
    version: "0.0.0".to_string(),
    client_auth: None,
    provider_auth: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
    session_rlm_depth: None,
    prompt_stash: std::sync::Arc::default(),
    session_has_children: false,
    restore_dock_focus: false,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  }
}

fn empty_prompt_input() -> eukhe_types::daemon::PromptInput {
  eukhe_types::daemon::PromptInput {
    content: None,
    images: None,
    streaming_behavior: None,
    queue_if_busy: None,
    expand_prompt_templates: None,
    source: None,
    agent_message_id: None,
    custom_message: None,
    queue_key: None,
    prefix_messages: None,
    admission_id: None,
    rlm_notice_nonce: None,
    reply_to: None,
  }
}

async fn create_session(socket: &Path, dir: &Path) -> String {
  create_session_with(socket, dir, &scripted_engine(dir)).await
}

async fn create_session_with(socket: &Path, dir: &Path, script: &Path) -> String {
  let (client, _events) = eukhe_client::daemon_client::DaemonClient::connect(socket)
    .await
    .expect("connect supervisor");
  let data = client
    .request_ok(DaemonCommand::Create {
      id: None,
      session_path: None,
      continue_recent: None,
      no_session: None,
      name: None,
      config: Some(json!({
          "cwd": dir.display().to_string(),
          "sessionDir": dir.join("agent").join("sessions").display().to_string(),
          "script": script.display().to_string(),
      })),
      runtime_metadata: None,
      lifecycle: None,
      env: None,
      launch_env: None,
      rest: serde_json::Map::default(),
    })
    .await
    .expect("create session");
  client.close();
  data
    .get("activeSessionId")
    .or_else(|| data.get("id"))
    .and_then(Value::as_str)
    .expect("session id")
    .to_string()
}

async fn assert_roster_answers_fast(socket: &Path, dir: &Path) {
  let session = create_session(socket, dir).await;
  let (client, _events) = eukhe_client::daemon_client::DaemonClient::connect(socket)
    .await
    .expect("connect supervisor");
  let deadline = Instant::now() + Duration::from_mins(2);
  let mut last_error = String::new();
  let data = loop {
    assert!(
      Instant::now() < deadline,
      "get_mcp_connections never answered; last error: {last_error}"
    );
    let request_started = Instant::now();
    let request = client
      .request_ok(DaemonCommand::GetMcpConnections {
        id: None,
        active_session_id: session.clone(),
        rest: serde_json::Map::default(),
      })
      .await;
    let elapsed = request_started.elapsed();
    assert!(
      elapsed < Duration::from_secs(5),
      "get_mcp_connections took {elapsed:?}: the view open must be instant"
    );
    match request {
      Err(error) => {
        last_error = format!("{error:#}");
        tokio::time::sleep(Duration::from_secs(1)).await;
      }
      Ok(data) => break data,
    }
  };
  client.close();
  let connections = data
    .get("connections")
    .and_then(Value::as_array)
    .expect("connections array");
  let fixture = connections
    .iter()
    .find(|entry| entry.get("server").and_then(Value::as_str) == Some("fixture-echo"))
    .expect("fixture-echo entry");
  assert_eq!(fixture.get("connected"), Some(&json!(true)));
  assert_eq!(fixture.get("authKind"), Some(&json!("stdio")));
  assert_eq!(fixture.get("tools"), None, "no tools overlay: {fixture}");
  assert_eq!(fixture.get("error"), None, "no error overlay: {fixture}");
  let linear = connections
    .iter()
    .find(|entry| entry.get("server").and_then(Value::as_str) == Some("linear"))
    .expect("linear entry");
  assert_eq!(linear.get("connected"), Some(&json!(false)));
  assert_eq!(linear.get("authKind"), Some(&json!("subscription")));
  let services = data
    .get("services")
    .and_then(Value::as_array)
    .expect("services array");
  let fixture_card = services
    .iter()
    .find(|service| service.get("serviceId").and_then(Value::as_str) == Some("fixture-echo"))
    .expect("fixture-echo card");
  assert_eq!(
    fixture_card.get("connectionStatus"),
    Some(&json!("connected")),
    "the user stdio card: {fixture_card}"
  );
  assert_eq!(fixture_card.get("source"), Some(&json!("user")));
  assert_eq!(
    fixture_card.get("connectionIds"),
    Some(&json!(["fixture-echo"])),
    "the account id joins the card: {fixture_card}"
  );
  assert_eq!(
    services[0].get("serviceId"),
    Some(&json!("fixture-echo")),
    "connected cards lead (TS rank): {services:?}"
  );
}

#[tokio::test]
async fn mcp_view_lists_the_configured_mock_connection() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  std::fs::create_dir_all(dir.path().join("agent").join("sessions")).expect("session dir");
  let supervisor = spawn_supervisor(dir.path());

  assert_roster_answers_fast(&supervisor.0.socket, dir.path()).await;

  let plan = eukhe_tui::interactive::HeadlessPlan {
    steps: vec![
      eukhe_tui::interactive::HeadlessStep::Submit("/mcp".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "fixture-echo".to_string(),
        timeout_ms: 5_000,
      },
      eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Esc,
        crossterm::event::KeyModifiers::NONE,
      )),
      eukhe_tui::interactive::HeadlessStep::Submit("/mcp".to_string()),
      eukhe_tui::interactive::HeadlessStep::WaitRender {
        needle: "Enter manage accounts - Esc close".to_string(),
        timeout_ms: 5_000,
      },
      eukhe_tui::interactive::HeadlessStep::Key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Enter,
        crossterm::event::KeyModifiers::NONE,
      )),
      eukhe_tui::interactive::HeadlessStep::Submit("/mcp logout fixture-echo".to_string()),
    ],
    width: 110,
    height: 30,
  };
  let options = headless_options(&supervisor.0.socket, dir.path());
  let outcome = eukhe_tui::interactive::run_interactive(
    options,
    eukhe_tui::interactive::UiMode::Headless(plan),
  )
  .await
  .expect("interactive run");
  assert!(!outcome.frames.is_empty(), "frames were captured");
  let rendered = outcome.frames.join("\n");

  assert!(
    rendered.contains("Search MCP connections"),
    "search field rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("fixture-echo"),
    "connection row rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("Connected"),
    "status rendered:\n{rendered}"
  );
  assert!(
    rendered.contains("Enter manage accounts - Esc close"),
    "key hint rendered:\n{rendered}"
  );
  assert!(
    !rendered.contains("Echoes the message argument back."),
    "no live tool detail: {rendered}"
  );
  let last_open = outcome
    .frames
    .iter()
    .rposition(|frame| frame.contains("Search MCP connections"))
    .expect("the view rendered");
  assert!(
    outcome.frames[last_open + 1..]
      .iter()
      .any(|frame| !frame.contains("Search MCP connections")),
    "the view closed on Esc:\n{rendered}"
  );
  assert!(
    rendered.contains("/mcp is not available in this client yet"),
    "Enter dispatched the login and the logout arm stayed routed:\n{rendered}"
  );
}

#[tokio::test]
async fn get_mcp_connections_answers_instantly_mid_turn() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  std::fs::create_dir_all(dir.path().join("agent").join("sessions")).expect("session dir");
  let supervisor = spawn_supervisor(dir.path());
  let script = held_engine(dir.path());
  let session = create_session_with(&supervisor.0.socket, dir.path(), &script).await;
  let (client, _events) = eukhe_client::daemon_client::DaemonClient::connect(&supervisor.0.socket)
    .await
    .expect("connect supervisor");
  client
    .request_ok(DaemonCommand::Prompt {
      id: None,
      active_session_id: session.clone(),
      message: "hold this turn open".to_string(),
      input: empty_prompt_input(),
      rest: serde_json::Map::default(),
    })
    .await
    .expect("start the held turn");
  tokio::time::sleep(Duration::from_millis(1_000)).await;
  let started = Instant::now();
  let data = client
    .request_ok(DaemonCommand::GetMcpConnections {
      id: None,
      active_session_id: session.clone(),
      rest: serde_json::Map::default(),
    })
    .await
    .expect("mid-turn get_mcp_connections");
  let elapsed = started.elapsed();
  assert!(
        elapsed < Duration::from_secs(5),
        "mid-turn get_mcp_connections took {elapsed:?}: the catalog open must be instant (the TS picker reads local state; the old handler waited out the session-build bound and froze the open mid-turn)"
    );
  let connections = data
    .get("connections")
    .and_then(Value::as_array)
    .expect("connections array");
  assert!(
    connections.iter().any(|entry| {
      entry.get("server").and_then(Value::as_str) == Some("fixture-echo")
        && entry.get("connected") == Some(&json!(true))
    }),
    "the roster answered mid-turn: {connections:?}"
  );
  client.close();
}
