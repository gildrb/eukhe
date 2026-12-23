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
          write_json(&mut writer, &attach_data(id, "info panel session"));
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
    width: 110,
    height: 30,
  };
  let outcome = runtime
    .block_on(run_interactive(options(socket), UiMode::Headless(plan)))
    .expect("interactive run");
  handle.join().expect("mock supervisor finished");
  outcome.frames
}

fn submit(text: &str) -> HeadlessStep {
  HeadlessStep::Submit(text.to_string())
}

fn key(code: KeyCode) -> HeadlessStep {
  HeadlessStep::Key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn wait_render(needle: &str) -> HeadlessStep {
  HeadlessStep::WaitRender {
    needle: needle.to_string(),
    timeout_ms: 30_000,
  }
}

fn wait_gone(needle: &str) -> HeadlessStep {
  HeadlessStep::WaitGone {
    needle: needle.to_string(),
    timeout_ms: 30_000,
  }
}

const PANEL_HINT: &str = "Esc close";

#[test]
fn info_commands_open_inline_panels_that_esc_closes_without_transcript_rows() {
  let steps = vec![
    submit("/context"),
    wait_render("Tokens"),
    key(KeyCode::Down),
    key(KeyCode::Esc),
    wait_gone(PANEL_HINT),
    // `/session`: the Session Info rows, same open/close cycle.
    submit("/session"),
    wait_render("Session Info"),
    key(KeyCode::Esc),
    wait_gone(PANEL_HINT),
    // `/system-prompt`: the unbounded document, paged by the panel's
    // page keys.
    submit("/system-prompt"),
    wait_render("chars)"),
    key(KeyCode::PageDown),
    key(KeyCode::Esc),
    wait_gone(PANEL_HINT),
    // `/logs`: the client-side directory listing.
    submit("/logs"),
    wait_render("Directory:"),
    key(KeyCode::Esc),
    wait_gone(PANEL_HINT),
    // `/changelog`: the What's New title rides the panel.
    submit("/changelog"),
    wait_render("What's New"),
    key(KeyCode::Esc),
    wait_gone(PANEL_HINT),
    // `/hotkeys`: the guide's first rows ride the panel, End jumps
    // the scrollable window to the guide's bottom, Esc closes.
    submit("/hotkeys"),
    wait_render("Move cursor / browse history"),
    key(KeyCode::End),
    wait_render("Scroll to bottom and follow output"),
    key(KeyCode::Esc),
    wait_gone(PANEL_HINT),
    // `/list`: the live-sessions listing (the mock daemon answers an
    // empty roster).
    submit("/list"),
    wait_render("live sessions:"),
    key(KeyCode::Esc),
    wait_gone(PANEL_HINT),
    key(KeyCode::Char('?')),
    key(KeyCode::Esc),
  ];
  let frames = run_plan(steps);
  assert!(!frames.is_empty(), "frames were captured");
  let rendered = frames.join("\n");

  // The panel grammar rendered: the scroll keys and the close key.
  assert!(
    rendered.contains("up/down scroll - Esc close"),
    "the panel hint rendered:\n{rendered}"
  );
  // The scrollable window scrolled: End put the guide's last rows on
  // the screen (the first window never shows them).
  assert!(
    rendered.contains("Scroll to bottom and follow output"),
    "the End key jumped the panel to the guide's bottom:\n{rendered}"
  );
  assert!(
    !rendered.contains("full reference"),
    "the removed ? guide must never mount:\n{rendered}"
  );
  assert!(
    !rendered.contains("quick shortcuts"),
    "the removed ? guide's vocabulary is gone:\n{rendered}"
  );

  let last = frames.last().expect("frames");
  assert!(
    last.contains(" [T] /tmp"),
    "the composer's status line returned after every panel closed:\n{last}"
  );
  for absent in [
    "Session Info",
    "Tokens",
    "Directory:",
    "What's New",
    "Move cursor / browse history",
    "live sessions:",
    "Use /context for token",
  ] {
    assert!(
      !last.contains(absent),
      "the panel content `{absent}` must not persist in the transcript:\n{last}"
    );
  }
}
