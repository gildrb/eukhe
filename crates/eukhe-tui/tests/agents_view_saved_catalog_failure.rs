#![allow(
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]
#![allow(clippy::too_many_lines)]
#![allow(clippy::struct_excessive_bools, clippy::fn_params_excessive_bools)]
#![allow(clippy::large_futures)]
#![allow(clippy::unnecessary_wraps)]

mod supervisor_wire;
use supervisor_wire::{respond, respond_failure, write_line};

use std::io::{BufRead, BufReader};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use eukhe_tui::agents_view::{AgentsHeadlessPlan, AgentsStep, AgentsViewOptions, AgentsViewUiMode};
use eukhe_tui::interactive::SessionSelection;
use serde_json::{json, Value};

const SAVED_SCAN_ERROR: &str = "the session scan failed: no such directory";

struct MockSupervisor {
  listener: UnixListener,
  saved_requests: Arc<Mutex<Vec<Value>>>,
}

impl MockSupervisor {
  fn bind(socket: &std::path::Path) -> Self {
    MockSupervisor {
      listener: UnixListener::bind(socket).expect("bind mock socket"),
      saved_requests: Arc::new(Mutex::new(Vec::new())),
    }
  }

  fn serve(self) {
    let (stream, _) = self.listener.accept().expect("accept view connection");
    stream
      .set_read_timeout(Some(std::time::Duration::from_millis(100)))
      .expect("read timeout");
    let write_stream = stream.try_clone().expect("clone socket");
    let mut writer = write_stream;
    let mut reader = BufReader::new(stream);
    let hello = json!({
        "type": "daemon_hello",
        "protocol": { "name": "eukhe.daemon", "version": 7 },
        "serverCapabilities": [],
    });
    write_line(&mut writer, &hello);
    loop {
      let Some(line) = read_line(&mut reader) else {
        return;
      };
      let Ok(envelope) = serde_json::from_str::<Value>(&line) else {
        continue;
      };
      let id = envelope
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default();
      let command = envelope.get("command").cloned().unwrap_or(Value::Null);
      let command_type = command
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
      match command_type {
        "roster_subscribe" => {
          let roster = vec![json!({
              "agentId": "s1",
              "status": "idle",
              "summary": {
                  "sessionId": "s1",
                  "lifecycle": "live",
                  "activeSessionId": "s1-live",
                  "sessionFile": "/tmp/s1.jsonl",
                  "runtimeKind": "top-level",
                  "sessionName": "live one",
                  "messageCount": 2,
                  "rlmDepth": 0,
              },
          })];
          respond(
            &mut writer,
            id,
            "roster_subscribe",
            &json!({ "roster": roster }),
          );
        }
        "list_saved_sessions" => {
          self.saved_requests.lock().unwrap().push(command.clone());
          respond_failure(&mut writer, id, "list_saved_sessions", SAVED_SCAN_ERROR);
        }
        "roster_unsubscribe" => {
          respond(&mut writer, id, "roster_unsubscribe", &Value::Null);
          return;
        }
        other => {
          respond_failure(&mut writer, id, other, "not handled by the mock");
        }
      }
    }
  }
}

fn read_line(reader: &mut BufReader<UnixStream>) -> Option<String> {
  const QUIET_WINDOW_MS: u32 = 60;
  let mut quiet_windows: u32 = 0;
  let mut line = String::new();
  loop {
    match reader.read_line(&mut line) {
      Ok(0) => return None,
      Ok(_) if line.trim().is_empty() => {
        line.clear();
      }
      Ok(_) => return Some(line),
      Err(error)
        if matches!(
          error.kind(),
          std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        ) =>
      {
        quiet_windows += 1;
        if quiet_windows >= QUIET_WINDOW_MS {
          return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        line.clear();
      }
      Err(_) => return None,
    }
  }
}

fn view_options(socket: &std::path::Path) -> AgentsViewOptions {
  AgentsViewOptions {
    socket_path: socket.to_path_buf(),
    cwd: PathBuf::from("/tmp"),
    session_dir: Some(PathBuf::from("/tmp/none-such-sessions")),
    theme: eukhe_tui::theme::Theme::builtin("forge", eukhe_tui::theme::ColorMode::TrueColor),
    version: "0.0.0".to_string(),
    anchor_session_id: Some("ghost-01".to_string()),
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

#[tokio::test]
async fn a_terminal_saved_catalog_failure_settles_the_anchor_wait() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("agents-view.sock");
  let mock = MockSupervisor::bind(&socket);
  let saved_requests = Arc::clone(&mock.saved_requests);
  let server = std::thread::spawn(move || mock.serve());

  let plan = AgentsHeadlessPlan {
    steps: vec![
      // The roster snapshot and the failed catalog land inside the
      // settle window; the failure settles the anchor's wait.
      AgentsStep::WaitSettle { timeout_ms: 2000 },
      // Enter after the failure: the settled view opens the default
      // row; pre-settle it would re-arm the loading hint instead.
      AgentsStep::Key("enter".to_string()),
    ],
    width: 120,
    height: 36,
  };
  let outcome = eukhe_tui::agents_view::run_agents_view(
    view_options(&socket),
    AgentsViewUiMode::Headless(plan),
    None,
  )
  .await
  .expect("the agents view run")
  .outcome;

  // The saved catalog was asked for (the lifecycle's fetch really ran)
  // and answered with the terminal failure.
  {
    let requests = saved_requests.lock().unwrap();
    assert_eq!(
      requests.len(),
      1,
      "the saved-catalog fetch ran exactly once: {requests:?}"
    );
  }
  // The honest error survived to the frames (the status line carried it).
  let frames_text: String = outcome.frames.join("\n");
  assert!(
    frames_text.contains("Saved sessions unavailable"),
    "the frames carry the honest error: {frames_text}"
  );
  assert!(
    frames_text.contains(SAVED_SCAN_ERROR),
    "the error names the scan failure: {frames_text}"
  );
  assert!(
    !outcome
      .frames
      .last()
      .is_some_and(|frame| frame.contains("Still loading sessions")),
    "the settled view never re-arms the loading hint: {:?}",
    outcome.frames.last()
  );
  assert_eq!(
    outcome.selection,
    Some(SessionSelection::Attach("s1-live".to_string())),
    "Enter after the failure opens the default row (the settled anchor)"
  );

  // The mock served one connection; its thread ends with the run.
  let _ = server.join();
}

#[tokio::test]
async fn a_failed_fetch_rearms_on_the_next_query_change() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("agents-view.sock");
  let mock = MockSupervisor::bind(&socket);
  let saved_requests = Arc::clone(&mock.saved_requests);
  let server = std::thread::spawn(move || mock.serve());

  let plan = AgentsHeadlessPlan {
    steps: vec![
      AgentsStep::WaitSettle { timeout_ms: 2000 },
      // A query change after the failure re-arms the fetch.
      AgentsStep::Type("q".to_string()),
      AgentsStep::WaitSettle { timeout_ms: 2000 },
    ],
    width: 120,
    height: 36,
  };
  let outcome = eukhe_tui::agents_view::run_agents_view(
    view_options(&socket),
    AgentsViewUiMode::Headless(plan),
    None,
  )
  .await
  .expect("the agents view run")
  .outcome;

  let requests = saved_requests.lock().unwrap().clone();
  assert_eq!(
    requests.len(),
    2,
    "the query change after the failure re-armed the saved-catalog fetch: {requests:?}"
  );
  // The typed query survived into the outcome (the view state rides it).
  assert_eq!(outcome.query.as_deref(), Some("q"));
  let _ = server.join();
}
