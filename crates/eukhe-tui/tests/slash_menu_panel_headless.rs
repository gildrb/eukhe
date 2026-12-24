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

use eukhe_tui::interactive::{run_interactive, HeadlessPlan, HeadlessStep, UiMode};
use serde_json::json;

impl MockSupervisor {
  fn serve(self) {
    let (stream, mut writer) = self.accept(&[]);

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
        "get_commands" => {
          // No skill commands: the dropdown lists the builtin
          // registry alone, the plain slash menu.
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "get_commands",
                "success": true,
                "data": { "commands": [] },
            }),
          );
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
  }
}

const WIDTH: usize = 100;

fn run_plan(steps: Vec<HeadlessStep>) -> Vec<String> {
  std::env::remove_var("TMUX");
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("tui.sock");
  let supervisor = MockSupervisor::bind(&socket);
  let handle = std::thread::spawn(move || supervisor.serve());

  let runtime = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  let plan = HeadlessPlan {
    steps,
    width: WIDTH as u16,
    height: 30,
  };
  let outcome = runtime
    .block_on(run_interactive(options(socket), UiMode::Headless(plan)))
    .expect("interactive run");
  handle.join().expect("mock supervisor finished");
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
    // The command-catalog fetch lands in the background (the attach
    // spawns it); give the fold a beat before typing.
    HeadlessStep::WaitMs(300),
    HeadlessStep::Type("/".to_string()),
    HeadlessStep::SettleIdle,
    HeadlessStep::WaitMs(100),
  ];
  let frames = run_plan(steps);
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
