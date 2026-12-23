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

mod commands;
mod headless;
mod supervisor_wire;
use headless::options;
use supervisor_wire::write_json;

use std::os::unix::net::UnixListener;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
mod empty_session;
use empty_session::attach_data;

use eukhe_tui::interactive::{run_interactive, HeadlessPlan, HeadlessStep, UiMode};
use serde_json::json;

struct MockSupervisor {
  listener: UnixListener,
  shell_running: bool,
}

impl MockSupervisor {
  fn bind(socket: &std::path::Path, shell_running: bool) -> Self {
    MockSupervisor {
      listener: UnixListener::bind(socket).expect("bind mock socket"),
      shell_running,
    }
  }

  fn serve(self) {
    self
      .listener
      .set_nonblocking(true)
      .expect("nonblocking mock listener");
    let idle_window = std::time::Duration::from_millis(1500);
    let idle_until = std::time::Instant::now() + idle_window;
    let (stream, _) = loop {
      match self.listener.accept() {
        Ok(accepted) => break accepted,
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
          if std::time::Instant::now() >= idle_until {
            return;
          }
          std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Err(_) => return,
      }
    };
    // macOS accept(2) hands the connection the listener's O_NONBLOCK
    // (Linux does not); the serve below reads blocking.
    stream
      .set_nonblocking(false)
      .expect("blocking mock connection");
    let mut writer = stream.try_clone().expect("clone mock socket");

    write_json(
      &mut writer,
      &supervisor_wire::hello(json!(["kernel_bash_activity"])),
    );

    for request in commands::read(stream) {
      let (id, command_type, _) = request.parts();
      match command_type {
        "create" => {
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "create",
                "success": true,
                "data": {
                    "activeSessionId": "s1",
                    "id": "s1",
                    "sessionId": "sess-1",
                    "sessionFile": "/tmp/sess-1.jsonl",
                },
            }),
          );
        }
        "attach" => {
          write_json(&mut writer, &attach_data(id, "tray session"));
        }
        "list_kernel_bash" => {
          let activities = if self.shell_running {
            json!([
                {"id": "shell-1", "command": "render the frames", "pid": 4242, "status": "running"},
            ])
          } else {
            json!([])
          };
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "list_kernel_bash",
                "success": true,
                "data": { "activities": activities },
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
}

fn down() -> KeyEvent {
  KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)
}

fn up() -> KeyEvent {
  KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)
}

fn right() -> KeyEvent {
  KeyEvent::new(KeyCode::Right, KeyModifiers::NONE)
}

fn enter() -> KeyEvent {
  KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
}

fn escape() -> KeyEvent {
  KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)
}

fn run_plan(
  steps: Vec<HeadlessStep>,
  shell_running: bool,
) -> eukhe_tui::interactive::InteractiveOutcome {
  // The ambient TMUX variable adds a startup notice to the transcript;
  // scrub it so the run is the same inside tmux and out.
  std::env::remove_var("TMUX");
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("tui.sock");
  let supervisor = MockSupervisor::bind(&socket, shell_running);
  let handle = std::thread::spawn(move || supervisor.serve());

  let runtime = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  let plan = HeadlessPlan {
    steps,
    width: 100,
    height: 40,
  };
  let outcome = runtime
    .block_on(run_interactive(options(socket), UiMode::Headless(plan)))
    .expect("interactive run");
  handle.join().expect("mock supervisor finished");
  outcome
}

const ATTACHED: &str = "tray session";

const FOCUSED_ZERO_DOCK: &str = " - 0 subagents - 0 heartbeats - 0 shells";

#[test]
fn prompt_down_enters_the_all_zero_dock_and_enter_opens_subagents() {
  let steps = vec![
    HeadlessStep::WaitRender {
      needle: ATTACHED.to_string(),
      timeout_ms: 5_000,
    },
    HeadlessStep::Key(down()),
    HeadlessStep::WaitRender {
      needle: FOCUSED_ZERO_DOCK.to_string(),
      timeout_ms: 5_000,
    },
    HeadlessStep::Key(enter()),
    HeadlessStep::WaitMs(300),
  ];
  let outcome = run_plan(steps, false);
  assert!(
    outcome.return_to_agents_view,
    "Down then Enter opened the scoped agents view:\n{}",
    outcome.frames.join("\n")
  );
}

#[test]
fn prompt_down_reaches_every_empty_group() {
  let steps = vec![
    HeadlessStep::WaitRender {
      needle: ATTACHED.to_string(),
      timeout_ms: 5_000,
    },
    HeadlessStep::Key(down()),
    HeadlessStep::Key(right()),
    HeadlessStep::Key(enter()),
    HeadlessStep::WaitRender {
      needle: "No running or paused heartbeats".to_string(),
      timeout_ms: 5_000,
    },
    // The panel's exit lands back on its own dock item.
    HeadlessStep::Key(escape()),
    HeadlessStep::Key(right()),
    HeadlessStep::Key(enter()),
    HeadlessStep::WaitRender {
      needle: "No background commands".to_string(),
      timeout_ms: 5_000,
    },
  ];
  let outcome = run_plan(steps, false);
  let all = outcome.frames.join("\n");
  assert!(
    all.contains("No running or paused heartbeats"),
    "the empty heartbeats group opened its view:\n{all}"
  );
  assert!(
    all.contains("No background commands"),
    "the empty shells group opened its view:\n{all}"
  );
}

#[test]
fn prompt_down_reaches_the_shells_group_with_zero_subagents() {
  let steps = vec![
    HeadlessStep::WaitRender {
      needle: " - 1 shell".to_string(),
      timeout_ms: 5_000,
    },
    HeadlessStep::Key(down()),
    HeadlessStep::Key(right()),
    HeadlessStep::Key(right()),
    HeadlessStep::Key(enter()),
    HeadlessStep::WaitRender {
      needle: "render the frames".to_string(),
      timeout_ms: 5_000,
    },
  ];
  let outcome = run_plan(steps, true);
  let all = outcome.frames.join("\n");
  assert!(
    all.contains("render the frames"),
    "the shells group opened the bash view with the running shell:\n{all}"
  );
  assert!(!outcome.return_to_agents_view);
}

#[test]
fn up_and_esc_return_from_the_dock_to_the_prompt() {
  for back in [up(), escape()] {
    let steps = vec![
      HeadlessStep::WaitRender {
        needle: ATTACHED.to_string(),
        timeout_ms: 5_000,
      },
      HeadlessStep::Key(down()),
      HeadlessStep::Key(right()),
      HeadlessStep::Key(back),
      HeadlessStep::Key(enter()),
      HeadlessStep::Type("back at the prompt".to_string()),
      HeadlessStep::WaitRender {
        needle: "back at the prompt".to_string(),
        timeout_ms: 5_000,
      },
    ];
    let outcome = run_plan(steps, false);
    let all = outcome.frames.join("\n");
    assert!(
      all.contains("back at the prompt") && !all.contains("No running or paused heartbeats"),
      "{back:?} returned the focus to the prompt before the Enter:\n{all}"
    );
  }
}
