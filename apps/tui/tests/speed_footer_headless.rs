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

use std::os::unix::net::UnixStream;
mod mock_supervisor;
use mock_supervisor::MockSupervisor;

mod empty_session;
use empty_session::attach_data;

mod plan;

use eukhe_tui::interactive::HeadlessStep;
use serde_json::{json, Value};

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
          write_json(&mut writer, &attach_data(id, "speed session"));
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
          stream_turn(&mut writer);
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

fn stream_turn(writer: &mut UnixStream) {
  let event =
    |payload: Value| json!({ "type": "session_event", "activeSessionId": "s1", "event": payload });
  let stream_start_ms = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |d| d.as_millis() as i64)
    - 1500;
  write_json(writer, &event(json!({ "type": "turn_start" })));
  write_json(
    writer,
    &event(json!({
        "type": "message_start",
        "message": streamed_message("", stream_start_ms),
        "assistantMessageEvent": { "type": "start" },
    })),
  );
  write_json(
    writer,
    &event(json!({
        "type": "message_update",
        "message": streamed_message("thinking through it", stream_start_ms),
        "assistantMessageEvent": { "type": "text_delta", "delta": "thinking through it" },
    })),
  );
  write_json(
    writer,
    &event(json!({
        "type": "message_end",
        "message": {
            "role": "assistant",
            "content": [{ "type": "text", "text": "all done" }],
            "api": "scripted",
            "provider": "scripted",
            "model": "faux-1",
            "usage": {
                "input": 100,
                "output": 300,
                "cacheRead": 0,
                "cacheWrite": 0,
                "totalTokens": 400,
                "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 },
            },
            "stopReason": "stop",
            "timestamp": stream_start_ms,
        },
    })),
  );
  write_json(writer, &event(json!({ "type": "turn_end" })));
  write_json(
    writer,
    &event(json!({ "type": "agent_end", "messages": [] })),
  );
}

fn streamed_message(text: &str, timestamp: i64) -> Value {
  json!({
      "role": "assistant",
      "content": [{ "type": "text", "text": text }],
      "api": "scripted",
      "provider": "scripted",
      "model": "faux-1",
      "usage": {
          "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 0,
          "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 },
      },
      "stopReason": "stop",
      "timestamp": timestamp,
  })
}

use plan::run_plan;

#[test]
fn speed_command_toggles_the_footer_readout() {
  let steps = vec![
    HeadlessStep::Submit("/speed".to_string()),
    HeadlessStep::WaitMs(100),
    HeadlessStep::Submit("hello".to_string()),
    HeadlessStep::WaitIdle { timeout_ms: 10_000 },
    HeadlessStep::WaitMs(200),
    HeadlessStep::Submit("/speed off".to_string()),
    HeadlessStep::WaitMs(300),
    HeadlessStep::Submit("hello again".to_string()),
    HeadlessStep::WaitIdle { timeout_ms: 10_000 },
    HeadlessStep::WaitMs(300),
  ];
  let frames = run_plan(steps);
  assert!(!frames.is_empty(), "frames were captured");
  let all = frames.join("\n");
  assert!(
    all.contains("Speed display on")
      && all.contains("footer shows output tok/s per model response and a session average"),
    "the enable note rendered:\n{all}"
  );
  assert!(
    all.contains("Speed display off"),
    "the disable note rendered:\n{all}"
  );
  let readout_row = |frame: &str| {
    frame.lines().any(|line| {
      line.trim_start().starts_with(|c: char| c.is_ascii_digit()) && line.contains("tok/s")
    })
  };
  assert!(
    frames.iter().any(|frame| readout_row(frame)),
    "the footer readout rendered after the completed response:\n{all}"
  );
  let tail = frames
    .iter()
    .rev()
    .find(|frame| frame.contains("all done"))
    .expect("the second turn's completed message rendered");
  assert!(
    !readout_row(tail),
    "the readout is gone after /speed off:\n{tail}"
  );
}

#[test]
fn speed_command_rejects_bad_args() {
  let steps = vec![
    HeadlessStep::Submit("/speed maybe".to_string()),
    HeadlessStep::WaitMs(200),
  ];
  let frames = run_plan(steps);
  let all = frames.join("\n");
  assert!(
    all.contains("Usage: /speed [on|off]"),
    "the usage error rendered:\n{all}"
  );
}
