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
use eukhe_tui::agents_view::AgentsViewScope;
mod empty_session;
use empty_session::attach_data;

use eukhe_tui::interactive::{run_interactive, HeadlessPlan, HeadlessStep, UiMode};
use serde_json::{json, Value};

struct MockSupervisor {
  listener: UnixListener,
  heartbeats: Option<Value>,
}

impl MockSupervisor {
  fn bind(socket: &std::path::Path, heartbeats: Option<Value>) -> Self {
    MockSupervisor {
      listener: UnixListener::bind(socket).expect("bind mock socket"),
      heartbeats,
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

    write_json(&mut writer, &supervisor_wire::hello(json!([])));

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
          write_json(&mut writer, &attach_data(id, "dock arrows session"));
        }
        "heartbeats_list" => {
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "heartbeats_list",
                "success": true,
                "data": self.heartbeats.clone().unwrap_or_else(|| json!({})),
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

fn canary_heartbeats() -> Value {
  json!({
      "heartbeats": [
          {
              "job": {
                  "id": "hb-1",
                  "status": "active",
                  "source": "heartbeat",
                  "activeSessionId": "s1",
                  "sessionId": "sess-1",
                  "label": "lane canary",
                  "schedule": { "kind": "interval", "expression": "every 30m" },
              },
          },
      ],
  })
}

fn alt_a() -> KeyEvent {
  KeyEvent::new(KeyCode::Char('a'), KeyModifiers::ALT)
}

fn right() -> KeyEvent {
  KeyEvent::new(KeyCode::Right, KeyModifiers::NONE)
}

fn left() -> KeyEvent {
  KeyEvent::new(KeyCode::Left, KeyModifiers::NONE)
}

fn enter() -> KeyEvent {
  KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
}

fn escape() -> KeyEvent {
  KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)
}

fn run_plan(
  steps: Vec<HeadlessStep>,
  heartbeats: Option<Value>,
) -> eukhe_tui::interactive::InteractiveOutcome {
  // The ambient TMUX variable adds a startup notice to the transcript;
  // scrub it so the run is the same inside tmux and out.
  std::env::remove_var("TMUX");
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("tui.sock");
  let supervisor = MockSupervisor::bind(&socket, heartbeats);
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

#[test]
fn dock_arrows_visit_each_empty_section_in_order_both_directions() {
  let steps = vec![
    HeadlessStep::WaitRender {
      needle: "dock arrows session".to_string(),
      timeout_ms: 5_000,
    },
    // Focus the dock: the selection starts on the subagents section.
    HeadlessStep::Key(alt_a()),
    HeadlessStep::WaitMs(100),
    // One right press lands on the EMPTY heartbeats section — the
    // old skip stepped straight over it.
    HeadlessStep::Key(right()),
    HeadlessStep::WaitMs(100),
    HeadlessStep::Key(enter()),
    HeadlessStep::WaitRender {
      needle: "No running or paused heartbeats".to_string(),
      timeout_ms: 5_000,
    },
    HeadlessStep::Key(escape()),
    HeadlessStep::WaitMs(100),
    // The next press in order: the empty shells section.
    HeadlessStep::Key(right()),
    HeadlessStep::WaitMs(100),
    HeadlessStep::Key(enter()),
    HeadlessStep::WaitRender {
      needle: "No background commands".to_string(),
      timeout_ms: 5_000,
    },
    HeadlessStep::Key(escape()),
    HeadlessStep::WaitMs(100),
    // Left walks the same sections in reverse: shells -> heartbeats.
    HeadlessStep::Key(left()),
    HeadlessStep::WaitMs(100),
    HeadlessStep::Key(enter()),
    HeadlessStep::WaitRender {
      needle: "No running or paused heartbeats".to_string(),
      timeout_ms: 5_000,
    },
    HeadlessStep::Key(escape()),
    HeadlessStep::WaitMs(100),
    // Left from the heartbeats section lands on the subagents section —
    // the reverse walk's last stop before the row's first section.
    HeadlessStep::Key(left()),
    HeadlessStep::WaitMs(100),
    HeadlessStep::Key(left()),
    HeadlessStep::WaitMs(300),
  ];
  let outcome = run_plan(steps, None);
  let all = outcome.frames.join("\n");
  // The focused dock shows every section, empty ones included, with
  // its live count.
  assert!(
    all.contains(" - 0 subagents - 0 heartbeats - 0 shells"),
    "the focused dock renders every section with its zero count:\n{all}"
  );
  // Entering an empty section opens its view, and the empty state is
  // the pane's own grammar row.
  assert!(
    all.contains("No running or paused heartbeats"),
    "the empty heartbeats section opens its view's empty state:\n{all}"
  );
  assert!(
    all.contains("No background commands"),
    "the empty shells section opens its view's empty state:\n{all}"
  );
  // The left handoff from the subagents section reached the scoped
  // agents view (the subagents section's destination).
  assert!(
    outcome.return_to_agents_view,
    "left from the subagents selection hands the pane to the agents view"
  );
}

#[test]
fn dock_arrows_visit_the_same_sections_when_one_has_rows() {
  let steps = vec![
    // The dock row shows the filled section's live count beside the
    // other sections' zeros.
    HeadlessStep::WaitRender {
      needle: " 1 heartbeat".to_string(),
      timeout_ms: 5_000,
    },
    // The identical right-walk: one press to the heartbeats section.
    HeadlessStep::Key(alt_a()),
    HeadlessStep::WaitMs(100),
    HeadlessStep::Key(right()),
    HeadlessStep::WaitMs(100),
    HeadlessStep::Key(enter()),
    HeadlessStep::WaitRender {
      needle: "lane canary".to_string(),
      timeout_ms: 5_000,
    },
    HeadlessStep::Key(escape()),
    HeadlessStep::WaitMs(100),
    // The second press: the empty shells section — the row-bearing
    // section never shifts the cycle.
    HeadlessStep::Key(right()),
    HeadlessStep::WaitMs(100),
    HeadlessStep::Key(enter()),
    HeadlessStep::WaitRender {
      needle: "No background commands".to_string(),
      timeout_ms: 5_000,
    },
    HeadlessStep::Key(escape()),
    HeadlessStep::WaitMs(100),
    // The identical left-walk: one press back to the row-bearing
    // heartbeats section.
    HeadlessStep::Key(left()),
    HeadlessStep::WaitMs(100),
    HeadlessStep::Key(enter()),
    HeadlessStep::WaitRender {
      needle: "lane canary".to_string(),
      timeout_ms: 5_000,
    },
    HeadlessStep::Key(escape()),
    HeadlessStep::WaitMs(100),
  ];
  let outcome = run_plan(steps, Some(canary_heartbeats()));
  let all = outcome.frames.join("\n");
  assert!(
    all.contains(" - 0 subagents - 1 heartbeat - 0 shells"),
    "the focused dock reads the live counts:\n{all}"
  );
  assert!(
    all.contains("lane canary"),
    "the filled heartbeats section lists its rows:\n{all}"
  );
  assert!(!outcome.return_to_agents_view);
}

#[test]
fn left_from_the_subagents_selection_opens_the_agents_view() {
  let steps = vec![
    HeadlessStep::WaitRender {
      needle: "dock arrows session".to_string(),
      timeout_ms: 5_000,
    },
    // Focus the dock: the selection starts on the subagents
    // section.
    HeadlessStep::Key(alt_a()),
    HeadlessStep::WaitMs(100),
    // The operator's left: one press, the agents view.
    HeadlessStep::Key(left()),
    HeadlessStep::WaitMs(300),
  ];
  let outcome = run_plan(steps, None);
  assert!(
    outcome.return_to_agents_view,
    "left from the subagents selection hands the pane to the agents view"
  );
  let all = outcome.frames.join("\n");
  assert!(
    all.contains(" 0 subagents"),
    "the dock row mounted before the handoff:\n{all}"
  );
}

#[test]
fn an_all_zero_dock_renders_and_opens_the_empty_scoped_agents_view() {
  let steps = vec![
    HeadlessStep::WaitRender {
      needle: "dock arrows session".to_string(),
      timeout_ms: 5_000,
    },
    HeadlessStep::Key(alt_a()),
    HeadlessStep::WaitRender {
      needle: " - 0 subagents - 0 heartbeats - 0 shells".to_string(),
      timeout_ms: 5_000,
    },
    HeadlessStep::Key(enter()),
  ];
  let outcome = run_plan(steps, None);
  let all = outcome.frames.join("\n");
  assert!(
    all.contains(" - 0 subagents - 0 heartbeats - 0 shells"),
    "the focused all-zero dock renders:\n{all}"
  );
  let attached = outcome
    .frames
    .iter()
    .find(|frame| frame.contains("dock arrows session"))
    .expect("an attached frame");
  assert!(
    !attached.contains("subagents"),
    "the unfocused all-zero dock shows no segment:\n{attached}"
  );
  assert!(
    outcome.return_to_agents_view,
    "Enter opened the scoped agents view"
  );
  assert_eq!(
    outcome.agents_view_scope,
    Some(AgentsViewScope {
      session_id: Some("sess-1".to_string()),
      active_session_id: Some("s1".to_string()),
      session_name: Some("dock arrows session".to_string()),
    })
  );
}
