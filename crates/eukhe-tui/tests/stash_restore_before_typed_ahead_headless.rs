#![allow(clippy::too_many_lines, clippy::large_futures)]

mod commands;
mod headless;
mod supervisor_wire;
use supervisor_wire::write_json;

use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
mod empty_session;
use empty_session::snapshot::Snapshot;
use eukhe_tui::interactive::{
  run_interactive, HeadlessPlan, HeadlessStep, InteractiveOptions, SessionSelection, UiMode,
};
use serde_json::{json, Value};

const REOPEN_ATTACH_STALL_MS: u64 = 1_500;

fn ctrl_d() -> KeyEvent {
  KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL)
}

fn ctrl_q() -> KeyEvent {
  KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL)
}

struct MockSupervisor {
  listener: UnixListener,
}

impl MockSupervisor {
  fn bind(socket: &std::path::Path) -> Self {
    MockSupervisor {
      listener: UnixListener::bind(socket).expect("bind mock socket"),
    }
  }

  fn serve(self) {
    let (first, _) = self.listener.accept().expect("accept first");
    serve_connection(first, false);
    let (second, _) = self.listener.accept().expect("accept second");
    serve_connection(second, true);
  }
}

fn serve_connection(stream: UnixStream, stall_attach: bool) {
  let write_stream = stream.try_clone().expect("clone mock socket");
  let mut writer = write_stream;

  write_json(
    &mut writer,
    &supervisor_wire::hello(json!(["kernel_bash_activity"])),
  );

  for request in commands::read(stream) {
    let (id, command_type, _) = request.parts();
    match command_type {
      "attach" => {
        if stall_attach {
          std::thread::sleep(std::time::Duration::from_millis(REOPEN_ATTACH_STALL_MS));
        }
        write_json(&mut writer, &attach_data(id));
      }
      "heartbeats_list" => {
        write_json(
          &mut writer,
          &json!({
              "type": "response",
              "id": id,
              "command": "heartbeats_list",
              "success": true,
              "data": { "heartbeats": [] },
          }),
        );
      }
      "list_kernel_bash" => {
        write_json(
          &mut writer,
          &json!({
              "type": "response",
              "id": id,
              "command": "list_kernel_bash",
              "success": true,
              "data": { "activities": [] },
          }),
        );
      }
      "get_session_stats" => {
        write_json(
          &mut writer,
          &json!({
              "type": "response",
              "id": id,
              "command": "get_session_stats",
              "success": true,
              "data": {
                  "contextUsage": { "tokens": 1200, "contextWindow": 200_000 },
                  "cost": 0.01,
              },
          }),
        );
      }
      _ => {
        write_json(
          &mut writer,
          &json!({
              "type": "response",
              "id": id,
              "command": command_type,
              "success": true,
              "data": {},
          }),
        );
      }
    }
  }
}

fn attach_data(id: &str) -> Value {
  empty_session::attach_data(
    id,
    Snapshot {
      model: json!("faux-1"),
      ..Snapshot::from("stash reopen probe")
    },
  )
}

fn options(
  socket: PathBuf,
  keybindings: eukhe_tui::keybindings::KeybindingsManager,
) -> InteractiveOptions {
  InteractiveOptions {
    session: SessionSelection::Attach("s1".to_string()),
    keybindings,
    ..headless::options(socket)
  }
}

#[test]
fn the_reopen_restores_the_stash_before_the_queued_exit_key_evaluates() {
  std::env::remove_var("TMUX");
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("tui.sock");
  let supervisor = MockSupervisor::bind(&socket);
  let handle = std::thread::spawn(move || supervisor.serve());

  // The shared stash store: the first run's auto-stash is the second
  // run's restore-on-open head.
  let stash: std::sync::Arc<std::sync::Mutex<eukhe_tui::prompt_stash::PromptStashStore>> =
    std::sync::Arc::default();

  let runtime = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");

  // Run one: type the draft, then leave for the agents view — the draft
  // auto-stashes as the session's restore-on-open head on the way out.
  let mut first = options(socket.clone(), agents_view_exit_bindings());
  first.prompt_stash = std::sync::Arc::clone(&stash);
  let first_plan = HeadlessPlan {
    steps: vec![
      HeadlessStep::Type("the stashed draft".to_string()),
      HeadlessStep::Key(ctrl_q()),
    ],
    width: 100,
    height: 30,
  };
  let first_outcome = runtime
    .block_on(run_interactive(first, UiMode::Headless(first_plan)))
    .expect("first interactive run");

  // Run two: reopen the SAME session against the stalled attach and
  // press Ctrl+D while the open is still in flight.
  let mut second = options(socket, eukhe_tui::keybindings::KeybindingsManager::new());
  second.prompt_stash = std::sync::Arc::clone(&stash);
  let second_plan = HeadlessPlan {
    steps: vec![
      HeadlessStep::Key(ctrl_d()),
      HeadlessStep::WaitRender {
        needle: "the stashed draft".to_string(),
        timeout_ms: 8_000,
      },
      HeadlessStep::WaitRender {
        needle: "Restored stashed prompt".to_string(),
        timeout_ms: 8_000,
      },
    ],
    width: 100,
    height: 30,
  };
  let second_outcome = runtime
    .block_on(run_interactive(second, UiMode::Headless(second_plan)))
    .expect("second interactive run");
  handle.join().expect("mock supervisor finished");

  let frames = second_outcome.frames.join("\n");
  assert!(
    frames.contains("the stashed draft"),
    "the stashed draft must return to the reopened editor before any \
         queued input dispatches; frames:\n{frames}"
  );
  assert!(
    frames.contains("Restored stashed prompt"),
    "the restore notice must land with the restored draft; frames:\n{frames}"
  );
  assert!(
    !second_outcome.frames.is_empty(),
    "the run exited during the stalled reopen instead of restoring the draft"
  );
  // The first run must have taken the agents-view way out (the handoff
  // that auto-stashes): the draft rode the shared store into run two.
  assert!(
    first_outcome.return_to_agents_view,
    "the first run must hand off to the agents view so its draft \
         auto-stashes as the restore-on-open head"
  );
}

fn agents_view_exit_bindings() -> eukhe_tui::keybindings::KeybindingsManager {
  use std::collections::BTreeMap;
  let config = [("app.session.resume".to_string(), vec!["ctrl+q".to_string()])]
    .into_iter()
    .collect::<BTreeMap<_, _>>();
  eukhe_tui::keybindings::KeybindingsManager::with_user_bindings(&config)
}
