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
use supervisor_wire::{write_json, write_session_event};

mod mock_supervisor;
use mock_supervisor::MockSupervisor;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
mod empty_session;
use empty_session::attach_data;

mod plan;

use eukhe_tui::interactive::HeadlessStep;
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
        "attach" => {
          write_json(&mut writer, &attach_data(id, "recall session"));
        }
        "heartbeats_list" => {
          // One in-scope heartbeat row: the dock renders its
          // heartbeats group, and that group is selectable.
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
                                "label": "dock recall beat",
                                "schedule": {
                                    "kind": "interval",
                                    "expression": "every 30m",
                                },
                            },
                        },
                    ],
                },
            }),
          );
        }
        "prompt" => {
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "prompt",
                "success": true,
            }),
          );
          write_session_event(&mut writer, &json!({ "type": "turn_start" }));
          write_session_event(&mut writer, &json!({ "type": "turn_end" }));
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

use plan::run_plan;

fn assert_no_barrier_timeouts(frames: &[String]) {
  let all = frames.join("\n");
  assert!(
    !all.contains("timed out waiting"),
    "a plan barrier timed out (the step's condition never rendered):\n{all}"
  );
}

fn submit(prompt: &str) -> Vec<HeadlessStep> {
  vec![
    HeadlessStep::Type(prompt.to_string()),
    HeadlessStep::Key(enter()),
    HeadlessStep::WaitGone {
      needle: prompt.to_string(),
      timeout_ms: 3000,
    },
  ]
}

fn enter() -> KeyEvent {
  KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
}

fn up() -> KeyEvent {
  KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)
}

fn down() -> KeyEvent {
  KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)
}

fn alt_a() -> KeyEvent {
  KeyEvent::new(KeyCode::Char('a'), KeyModifiers::ALT)
}

fn escape() -> KeyEvent {
  KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)
}

fn right() -> KeyEvent {
  KeyEvent::new(KeyCode::Right, KeyModifiers::NONE)
}

fn wait_render(needle: &str) -> HeadlessStep {
  HeadlessStep::WaitRender {
    needle: needle.to_string(),
    timeout_ms: 3000,
  }
}

fn wait_gone(needle: &str) -> HeadlessStep {
  HeadlessStep::WaitGone {
    needle: needle.to_string(),
    timeout_ms: 3000,
  }
}

#[test]
fn up_walks_backward_down_forward_and_the_draft_returns() {
  let mut steps = Vec::new();
  steps.extend(submit("first prompt"));
  steps.extend(submit("second prompt"));
  steps.push(HeadlessStep::Key(up()));
  steps.push(wait_render("second prompt"));
  steps.push(HeadlessStep::Key(up()));
  steps.push(wait_gone("second prompt"));
  steps.push(wait_render("first prompt"));
  steps.push(HeadlessStep::Key(down()));
  steps.push(wait_gone("first prompt"));
  steps.push(wait_render("second prompt"));
  steps.push(HeadlessStep::Key(down()));
  steps.push(wait_gone("second prompt"));
  let frames = run_plan(steps);
  assert_no_barrier_timeouts(&frames);
  let last = frames.last().expect("the plan rendered frames");
  assert!(
    !last.contains("first prompt") && !last.contains("second prompt"),
    "the final Down returned to the empty draft, not a recalled prompt: {last:?}"
  );
}

#[test]
fn the_drafts_down_enters_the_dock_and_up_returns_before_the_recall() {
  let mut steps = Vec::new();
  // The dock's heartbeats group is mounted before the walk starts: the
  // frame carries its `◷ 1 heartbeat` row.
  steps.push(wait_render("heartbeat"));
  steps.extend(submit("first prompt"));
  steps.extend(submit("second prompt"));
  steps.push(HeadlessStep::Key(up()));
  steps.push(wait_render("second prompt"));
  // The overshoot: Down back to the draft, then the draft's own Down —
  // the press that enters the dock.
  steps.push(HeadlessStep::Key(down()));
  steps.push(wait_gone("second prompt"));
  steps.push(HeadlessStep::Key(down()));
  // The first Up only leaves the dock, so the second Up recalls the
  // NEWEST prompt (two recalls would have walked on to the older one).
  steps.push(HeadlessStep::Key(up()));
  steps.push(HeadlessStep::Key(up()));
  steps.push(wait_render("second prompt"));
  steps.push(HeadlessStep::WaitMs(100));
  let frames = run_plan(steps);
  assert_no_barrier_timeouts(&frames);
  let last = frames.last().expect("the plan rendered frames");
  assert!(
    last.contains("second prompt") && !last.contains("first prompt"),
    "the first Up left the dock and the second recalled the newest prompt: {last:?}"
  );
}

#[test]
fn alt_a_arrows_and_enter_still_open_the_dock_group_view_and_recall_survives_it() {
  let mut steps = Vec::new();
  steps.push(wait_render("heartbeat"));
  steps.extend(submit("first prompt"));
  steps.push(HeadlessStep::Key(alt_a()));
  // The dock's row starts the focus on the subagents group; one right
  // arrow steps to heartbeats (the rendered-group cycle).
  steps.push(HeadlessStep::Key(right()));
  steps.push(HeadlessStep::Key(enter()));
  steps.push(wait_render("Heartbeats"));
  steps.push(HeadlessStep::Key(escape()));
  steps.push(wait_gone("Heartbeats"));
  steps.push(HeadlessStep::Key(escape()));
  steps.push(HeadlessStep::Key(up()));
  steps.push(wait_render("first prompt"));
  let frames = run_plan(steps);
  assert_no_barrier_timeouts(&frames);
  let last = frames.last().expect("the plan rendered frames");
  assert!(
    last.contains("first prompt"),
    "the recall works right after the dock round trip: {last:?}"
  );
}
