#![cfg(target_os = "linux")]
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
use supervisor_wire::write_json;

use std::os::unix::net::UnixStream;
mod mock_supervisor;
use mock_supervisor::MockSupervisor;
use std::time::Duration;

use eukhe_tui::interactive::{run_interactive, HeadlessPlan, HeadlessStep, UiMode};
use serde_json::{json, Value};

fn resident_bytes() -> u64 {
  let statm = std::fs::read_to_string("/proc/self/statm").expect("read statm");
  let pages: u64 = statm
    .split_whitespace()
    .nth(1)
    .expect("resident field")
    .parse()
    .expect("page count");
  pages * 4096
}

const PLATEAU_BYTES: u64 = 256 * 1024 * 1024;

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
          let mut data = attach_data();
          data["id"] = json!(id);
          write_json(&mut writer, &data);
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

fn attach_data() -> Value {
  json!({
      "type": "response",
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
                  "sessionName": "rss session",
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
  })
}

const TURN_PACE: Duration = Duration::from_millis(50);

fn assistant(content: &Value) -> Value {
  json!({
      "role": "assistant",
      "content": content,
      "api": "scripted",
      "provider": "scripted",
      "model": "faux-1",
      "usage": {
          "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 0,
          "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 },
      },
      "stopReason": "stop",
      "timestamp": 1,
  })
}

fn stream_turn(writer: &mut UnixStream) {
  const DELTAS: usize = 30;
  std::thread::sleep(TURN_PACE);
  let event =
    |payload: Value| json!({ "type": "session_event", "activeSessionId": "s1", "event": payload });
  write_json(writer, &event(json!({ "type": "turn_start" })));
  write_json(
    writer,
    &event(json!({
        "type": "message_start",
        "message": { "role": "user", "content": "keep working", "timestamp": 1 },
    })),
  );
  // Assistant stream: start, deltas, tool call, end.
  write_json(
    writer,
    &event(json!({
        "type": "message_start",
        "message": assistant(&json!([{ "type": "text", "text": "" }])),
        "assistantMessageEvent": { "type": "start" },
    })),
  );
  for delta in 0..DELTAS {
    let text = format!("chunk {delta} with some content to render. ");
    write_json(
      writer,
      &event(json!({
          "type": "message_update",
          "message": assistant(&json!([
              { "type": "text", "text": text.repeat(delta + 1) },
              { "type": "toolCall", "id": "tc-1", "name": "bash", "arguments": { "command": "ls -la" } },
          ])),
          "assistantMessageEvent": { "type": "text_delta", "delta": text },
      })),
    );
  }
  write_json(
    writer,
    &event(json!({
        "type": "message_end",
        "message": assistant(&json!([
            { "type": "text", "text": "done with the turn" },
            { "type": "toolCall", "id": "tc-1", "name": "bash", "arguments": { "command": "ls -la" } },
        ])),
    })),
  );
  // Tool execution with partial and final results (large outputs).
  write_json(
    writer,
    &event(json!({
        "type": "tool_execution_start",
        "toolCallId": "tc-1",
        "toolName": "bash",
        "args": { "command": "ls -la" },
    })),
  );
  for partial in 0..4 {
    write_json(
      writer,
      &event(json!({
          "type": "tool_execution_update",
          "toolCallId": "tc-1",
          "toolName": "bash",
          "args": { "command": "ls -la" },
          "partialResult": {
              "content": [{ "type": "text", "text": format!("partial output {partial}: {}", "x".repeat(4096)) }]
          },
      })),
    );
  }
  write_json(
    writer,
    &event(json!({
        "type": "tool_execution_end",
        "toolCallId": "tc-1",
        "toolName": "bash",
        "result": {
            "content": [{ "type": "text", "text": format!("final output: {}", "y".repeat(16 * 1024)) }]
        },
        "isError": false,
    })),
  );
  write_json(writer, &event(json!({ "type": "turn_end" })));
  write_json(
    writer,
    &event(json!({ "type": "agent_end", "messages": [] })),
  );
}

#[test]
fn interactive_session_rss_plateaus_over_long_stream() {
  const TURNS: usize = 40;
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("tui.sock");
  let supervisor = MockSupervisor::bind(&socket);

  let mut steps = Vec::new();
  for turn in 0..TURNS {
    steps.push(HeadlessStep::Submit(format!("prompt {turn}")));
    steps.push(HeadlessStep::WaitIdle { timeout_ms: 30_000 });
  }
  let options = headless::options(socket);
  let plan = HeadlessPlan {
    steps,
    width: 100,
    height: 30,
  };

  // RSS sampler: every 100ms while the session runs.
  let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
  let samples = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u64>::new()));
  let recorded = std::sync::Arc::clone(&samples);
  let rss_thread = std::thread::spawn(move || loop {
    recorded.lock().unwrap().push(resident_bytes());
    if stop_rx.recv_timeout(Duration::from_millis(100)).is_ok() {
      break;
    }
  });

  let runtime = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  // The mock runs on its own blocking thread; the interactive loop runs
  // on the runtime.
  let handle = std::thread::spawn(move || supervisor.serve());
  let (outcome_tx, outcome_rx) = std::sync::mpsc::channel();
  std::thread::spawn(move || {
    let result = runtime.block_on(run_interactive(options, UiMode::Headless(plan)));
    let _ = outcome_tx.send(result);
  });

  let outcome = outcome_rx
    .recv_timeout(Duration::from_mins(5))
    .expect("interactive run finished");
  let _ = stop_tx.send(());
  let _ = rss_thread.join();
  let _ = handle.join();

  let outcome = outcome.expect("interactive run succeeded");
  assert_eq!(outcome.active_session_id, "s1");

  // Plateau analysis on the resident-memory samples.
  let samples = samples.lock().unwrap().clone();
  assert!(
    samples.len() >= 8,
    "RSS sampling looked broken ({} samples)",
    samples.len()
  );
  let first = samples[0];
  let warmup = samples[samples.len() / 4];
  let last_quarter = &samples[(samples.len() * 3) / 4..];
  let max_last = last_quarter.iter().copied().max().unwrap_or_default();
  println!(
    "rss samples: first={first} warmup={warmup} max_last_quarter={max_last} ({} samples)",
    samples.len()
  );
  assert!(
    max_last <= warmup + PLATEAU_BYTES,
    "TUI resident memory grew past the plateau allowance: warmup {warmup} bytes, \
         last-quarter max {max_last} bytes"
  );
  assert!(
    max_last <= first + PLATEAU_BYTES * 2,
    "TUI resident memory grew monotonically across the session: first {first}, \
         last-quarter max {max_last}"
  );
}
