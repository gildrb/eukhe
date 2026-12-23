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

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
mod empty_session;
use empty_session::attach_data;

use eukhe_tui::interactive::{
  run_interactive, HeadlessPlan, HeadlessStep, InteractiveOutcome, UiMode,
};
use serde_json::json;

impl MockSupervisor {
  fn serve(self) {
    let (stream, mut writer) = self.accept(&["kernel_bash_activity"]);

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
          write_json(&mut writer, &attach_data(id, "dock exit focus session"));
        }
        "heartbeats_list" => {
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "heartbeats_list",
                "success": true,
                "data": {
                    "heartbeats": [
                        {
                            "job": {
                                "id": "hb-1",
                                "status": "active",
                                "source": "heartbeat",
                                "activeSessionId": "s1",
                                "sessionId": "sess-1",
                                "label": "Workspace tidy",
                                "prompt": "tidy the workspace hourly",
                                "schedule": {"kind": "interval", "expression": "every 30m"},
                            },
                            "sessionName": "dock exit focus",
                            "firstMessage": "hello",
                        },
                    ]
                },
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
                "data": {
                    "activities": [
                        {"id": "shell-1", "command": "render the frames", "pid": 4242, "status": "running"},
                    ]
                },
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

fn run_plan(steps: Vec<HeadlessStep>) -> InteractiveOutcome {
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
    width: 100,
    height: 30,
  };
  let outcome = runtime
    .block_on(run_interactive(options(socket), UiMode::Headless(plan)))
    .expect("interactive run");
  handle.join().expect("mock supervisor finished");
  outcome
}

fn key(code: KeyCode) -> HeadlessStep {
  HeadlessStep::Key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn alt_a() -> HeadlessStep {
  HeadlessStep::Key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::ALT))
}

fn wait_render(needle: &str) -> HeadlessStep {
  HeadlessStep::WaitRender {
    needle: needle.to_string(),
    timeout_ms: 10_000,
  }
}

fn wait_gone(needle: &str) -> HeadlessStep {
  HeadlessStep::WaitGone {
    needle: needle.to_string(),
    timeout_ms: 10_000,
  }
}

fn heartbeats_exit_plan(exit: KeyCode) -> Vec<HeadlessStep> {
  vec![
    wait_render(" 1 heartbeat"),
    alt_a(),
    HeadlessStep::WaitMs(150),
    // The dock's focus starts on the subagents section (the default
    // selection): one right steps onto the Heartbeates item.
    key(KeyCode::Right),
    HeadlessStep::WaitMs(150),
    key(KeyCode::Enter),
    wait_render("Workspace tidy"),
    key(exit),
    wait_gone("Workspace tidy"),
    key(KeyCode::Enter),
    wait_render("Workspace tidy"),
  ]
}

fn shells_exit_plan(exit: KeyCode) -> Vec<HeadlessStep> {
  vec![
    // The barrier pins the panel's content (its row); the
    // navigation steps the rendered groups, empty ones included.
    wait_render(" 1 shell"),
    alt_a(),
    HeadlessStep::WaitMs(150),
    // Subagents -> Heartbeates -> the Shells item: one press, one
    // rendered group.
    key(KeyCode::Right),
    HeadlessStep::WaitMs(150),
    key(KeyCode::Right),
    HeadlessStep::WaitMs(150),
    key(KeyCode::Enter),
    wait_render("render the frames"),
    key(exit),
    wait_gone("render the frames"),
    key(KeyCode::Enter),
    wait_render("render the frames"),
  ]
}

#[test]
fn heartbeats_panel_esc_returns_to_the_dock_item() {
  let outcome = run_plan(heartbeats_exit_plan(KeyCode::Esc));
  let last = outcome.frames.last().expect("frames were captured");
  assert!(
    last.contains("Workspace tidy"),
    "the reopened Heartbeats panel owns the final frame:\n{last}"
  );
  assert!(
    !outcome.return_to_agents_view,
    "the exit stays in the chat view"
  );
}

#[test]
fn heartbeats_command_path_esc_returns_to_the_dock_item() {
  let outcome = run_plan(vec![
    wait_render(" 1 shell"),
    alt_a(),
    HeadlessStep::WaitMs(150),
    key(KeyCode::Right),
    HeadlessStep::WaitMs(150),
    key(KeyCode::Right),
    HeadlessStep::WaitMs(150),
    HeadlessStep::Submit("/heartbeats".to_string()),
    wait_render("Workspace tidy"),
    key(KeyCode::Esc),
    wait_gone("Workspace tidy"),
    key(KeyCode::Enter),
    wait_render("Workspace tidy"),
  ]);
  let last = outcome.frames.last().expect("frames were captured");
  assert!(
    last.contains("Workspace tidy"),
    "the reopened Heartbeats panel owns the final frame:\n{last}"
  );
  assert!(
    !last.contains("render the frames"),
    "the bash view (the stale pre-command selection) must not open:\n{last}"
  );
  assert!(
    !outcome.return_to_agents_view,
    "the exit stays in the chat view"
  );
}

#[test]
fn heartbeats_panel_left_returns_to_the_dock_item() {
  let outcome = run_plan(heartbeats_exit_plan(KeyCode::Left));
  let last = outcome.frames.last().expect("frames were captured");
  assert!(
    last.contains("Workspace tidy"),
    "the reopened Heartbeats panel owns the final frame:\n{last}"
  );
  assert!(
    !outcome.return_to_agents_view,
    "the exit stays in the chat view"
  );
}

#[test]
fn shells_panel_esc_returns_to_the_dock_item() {
  let outcome = run_plan(shells_exit_plan(KeyCode::Esc));
  let last = outcome.frames.last().expect("frames were captured");
  assert!(
    last.contains("render the frames"),
    "the reopened Shells panel owns the final frame:\n{last}"
  );
  assert!(
    !outcome.return_to_agents_view,
    "the exit stays in the chat view"
  );
}

#[test]
fn shells_panel_left_returns_to_the_dock_item() {
  let outcome = run_plan(shells_exit_plan(KeyCode::Left));
  let last = outcome.frames.last().expect("frames were captured");
  assert!(
    last.contains("render the frames"),
    "the reopened Shells panel owns the final frame:\n{last}"
  );
  assert!(
    !outcome.return_to_agents_view,
    "the exit stays in the chat view"
  );
}
