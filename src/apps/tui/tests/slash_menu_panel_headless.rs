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
mod mock_supervisor;
mod supervisor_wire;
use headless::options;
use supervisor_wire::write_json;

use mock_supervisor::MockSupervisor;

mod empty_session;
use empty_session::attach_data;

use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use eukhe_tui::interactive::{run_interactive, HeadlessPlan, HeadlessStep, UiMode};
use serde_json::json;

impl MockSupervisor {
  fn serve(self, defer_catalog_until: Option<&str>) -> Option<Instant> {
    let mut pending = None;
    let mut released = None;
    let (stream, mut writer) = self.accept(&[]);

    for request in commands::read(stream) {
      let (id, command_type, _) = request.parts();
      if defer_catalog_until == Some(command_type) {
        if let Some(response) = pending.take() {
          released = Some(Instant::now());
          write_json(&mut writer, &response);
        }
      }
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
        "get_commands" => {
          let response = json!({
              "type": "response",
              "id": id,
              "command": "get_commands",
              "success": true,
              "data": { "commands": [] },
          });
          if defer_catalog_until.is_some() {
            pending = Some(response);
          } else {
            write_json(&mut writer, &response);
          }
        }
        "attach" => {
          write_json(&mut writer, &attach_data(id, "slash menu session"));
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
        "detach" => {
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "detach",
                "success": true,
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
    released
  }
}

const WIDTH: usize = 100;

fn run_plan(steps: Vec<HeadlessStep>, defer_catalog_until: Option<&'static str>) -> Vec<String> {
  std::env::remove_var("TMUX");
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("tui.sock");
  let supervisor = MockSupervisor::bind(&socket);
  let handle = std::thread::spawn(move || supervisor.serve(defer_catalog_until));

  let runtime = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  let plan = HeadlessPlan {
    steps,
    width: WIDTH as u16,
    height: 30,
  };
  let started = Instant::now();
  let outcome = runtime
    .block_on(run_interactive(options(socket), UiMode::Headless(plan)))
    .expect("interactive run");
  let released = handle.join().expect("mock supervisor finished");
  if let Some(command) = defer_catalog_until {
    let elapsed = released.map(|at| at.duration_since(started));
    assert!(
      elapsed.is_some_and(|time| time < Duration::from_secs(1)),
      "expected {command} within one second while get_commands was pending, got {elapsed:?}"
    );
  }
  outcome.frames
}

fn is_selected_menu_row(line: &str) -> bool {
  line
    .trim_start()
    .strip_prefix("> ")
    .and_then(|rest| rest.chars().next())
    .is_some_and(|c| c.is_ascii_alphanumeric())
}

#[test]
fn slash_menu_opens_with_the_top_border_rule() {
  let steps = vec![
    HeadlessStep::WaitMs(300),
    HeadlessStep::Type("/".to_string()),
    HeadlessStep::SettleIdle,
    HeadlessStep::WaitMs(100),
  ];
  let frames = run_plan(steps, None);
  let frame = frames
    .iter()
    .rev()
    .find(|frame| frame.split('\n').any(is_selected_menu_row))
    .expect("a frame renders the open slash menu");
  let lines: Vec<&str> = frame.split('\n').collect();
  let marker = lines
    .iter()
    .position(|line| is_selected_menu_row(line))
    .expect("the selected marker row");
  assert!(
    marker > 0,
    "the marker row is not the frame's first row:\n{frame}"
  );
  assert_eq!(
    lines[marker - 1],
    "-".repeat(WIDTH),
    "the panel's top border sits directly above the menu rows:\n{frame}"
  );
}

#[test]
fn slash_menu_navigates_filters_and_runs_a_builtin_before_the_skill_catalog_replies() {
  let rendered = |needle: &str| HeadlessStep::WaitRender {
    needle: needle.to_string(),
    timeout_ms: 750,
  };
  let key = |code| HeadlessStep::Key(KeyEvent::new(code, KeyModifiers::NONE));
  let steps = vec![
    HeadlessStep::FrameGate,
    HeadlessStep::Type("/".to_string()),
    rendered("> settings"),
    key(KeyCode::Down),
    rendered("> model"),
    HeadlessStep::Type("cont".to_string()),
    rendered("> context"),
    key(KeyCode::Enter),
    rendered("Context"),
  ];
  let frames = run_plan(steps, Some("get_context_tree"));
  let mut selected = frames
    .iter()
    .flat_map(|frame| frame.lines())
    .filter(|line| is_selected_menu_row(line))
    .map(str::trim_start);
  assert!(selected
    .next()
    .is_some_and(|row| row.starts_with("> settings ")));
  assert!(selected.any(|row| row.starts_with("> model ")));
  assert!(selected.any(|row| row.starts_with("> context ")));
}
