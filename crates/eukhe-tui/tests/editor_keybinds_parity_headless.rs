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
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "attach",
                "success": true,
                "data": {
                    "protocol": { "name": "eukhe.daemon", "version": 7 },
                    "activeSessionId": "s1",
                    "snapshot": {
                        "activeSessionId": "s1",
                        "summary": { "id": "s1", "cwd": "/tmp" },
                        "state": {
                            "activeSessionId": "s1",
                            "cwd": "/tmp",
                            "sessionId": "sess-1",
                            "sessionName": "editing session",
                            "model": null,
                            "isStreaming": false,
                            "isCompacting": false,
                            "sessionActions": { "queuedCount": 0, "steering": [], "followUps": [] },
                        },
                        "messages": [],
                        "lastEventSequence": 0,
                        "lastEventCursor": null,
                    },
                    "client": { "id": "mock", "capabilities": [] },
                    "lastEventSequence": 0,
                    "lastEventCursor": null,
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
}

use plan::run_plan;

fn key(code: KeyCode, modifiers: KeyModifiers) -> HeadlessStep {
  HeadlessStep::Key(KeyEvent::new(code, modifiers))
}

fn undo_key() -> HeadlessStep {
  key(KeyCode::Char('7'), KeyModifiers::CONTROL)
}

fn redo_key() -> HeadlessStep {
  key(KeyCode::Char('Z'), KeyModifiers::CONTROL)
}

fn select_all_key() -> HeadlessStep {
  key(KeyCode::Char('A'), KeyModifiers::CONTROL)
}

fn ctrl_home() -> HeadlessStep {
  key(KeyCode::Home, KeyModifiers::CONTROL)
}

#[test]
fn paste_undo_redo_round_trip() {
  let frames = run_plan(vec![
    HeadlessStep::Type("draft before".to_string()),
    HeadlessStep::Paste("PASTED PAYLOAD".to_string()),
    undo_key(),
    redo_key(),
  ]);
  let all = frames.join("\n");
  assert!(
    all.contains("draft before"),
    "the draft text renders in the editor surface"
  );
  assert!(
    all.contains("PASTED PAYLOAD"),
    "the pasted payload renders after redo"
  );
  // The undo landed between: some frame shows the draft without the
  // payload (the paste undone) before the redo frame re-adds it.
  let undone = frames
    .iter()
    .any(|frame| frame.contains("draft before") && !frame.contains("PASTED PAYLOAD"));
  assert!(
    undone,
    "undo removes the whole paste in one press (pre-paste draft restored)"
  );
  let pasted_frame = frames
    .iter()
    .position(|frame| frame.contains("PASTED PAYLOAD"));
  // The LAST draft-without-payload frame is the undo frame (the first
  // one is the pre-paste typing).
  let undone_frame = frames
    .iter()
    .rposition(|frame| frame.contains("draft before") && !frame.contains("PASTED PAYLOAD"));
  assert!(
    match (pasted_frame, undone_frame) {
      (Some(pasted), Some(undone)) => undone > pasted,
      _ => false,
    },
    "the undo frame follows the paste frame (undo, not pre-paste state)"
  );
}

#[test]
fn select_all_replaces_and_undo_restores() {
  let frames = run_plan(vec![
    HeadlessStep::Type("original draft text".to_string()),
    select_all_key(),
    HeadlessStep::Type("replacement".to_string()),
    undo_key(),
  ]);
  let all = frames.join("\n");
  assert!(all.contains("replacement"), "the typed replace landed");
  let restored = frames
    .iter()
    .any(|frame| frame.contains("original draft text"));
  assert!(
    restored,
    "undo restores the replaced original after the select-all overwrite"
  );
  // The final frame shows the restored original.
  assert!(
    frames
      .last()
      .is_some_and(|frame| frame.contains("original draft text")),
    "the final frame is the restored original: {frames:?}"
  );
}

#[test]
fn shift_selection_backspace_deletes_the_selection() {
  let frames = run_plan(vec![
    HeadlessStep::Type("abcdef".to_string()),
    key(KeyCode::Left, KeyModifiers::SHIFT),
    key(KeyCode::Left, KeyModifiers::SHIFT),
    key(KeyCode::Backspace, KeyModifiers::NONE),
  ]);
  assert!(
    frames.last().is_some_and(|frame| frame.contains("abcd")),
    "backspace removed the whole two-char selection: {frames:?}"
  );
  assert!(
    frames.last().is_some_and(|frame| !frame.contains("abcde")),
    "the selection (not one character) was deleted: {frames:?}"
  );
}

#[test]
fn ctrl_home_jumps_to_the_start() {
  let frames = run_plan(vec![
    HeadlessStep::Type("tail text".to_string()),
    ctrl_home(),
    HeadlessStep::Type("HEAD ".to_string()),
  ]);
  assert!(
    frames
      .last()
      .is_some_and(|frame| frame.contains("HEAD tail text")),
    "the doc-start jump placed the insertion at the head: {frames:?}"
  );
}
