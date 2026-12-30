#![cfg(unix)]

mod headless;
mod supervisor_wire;
use headless::options;
use supervisor_wire::write_json;

use std::io::{BufRead, BufReader};
use std::os::unix::net::{UnixListener, UnixStream};

use eukhe_tui::interactive::{run_interactive, HeadlessPlan, HeadlessStep, UiMode};
use serde_json::{json, Value};

const WORDS: [&str; 6] = ["REPLYSTART", "w0", "w1", "w2", "w3", "REPLYEND"];
const SNAPSHOT_WORDS: usize = 3;
const SNAPSHOT_SEQUENCE: u64 = 40;

fn serve(listener: &UnixListener) {
  let (stream, _) = listener.accept().expect("accept");
  let mut writer = stream.try_clone().expect("clone mock socket");
  let mut reader = BufReader::new(stream);

  write_json(&mut writer, &supervisor_wire::hello(json!([])));

  let mut line = String::new();
  loop {
    line.clear();
    match reader.read_line(&mut line) {
      Ok(0) | Err(_) => break,
      Ok(_) => {}
    }
    let Ok(envelope) = serde_json::from_str::<Value>(line.trim()) else {
      continue;
    };
    let id = envelope.get("id").and_then(Value::as_str).unwrap_or("");
    let command_type = envelope
      .get("command")
      .and_then(|command| command.get("type"))
      .and_then(Value::as_str)
      .unwrap_or_default()
      .to_string();
    if command_type == "attach" {
      write_json(
        &mut writer,
        &json!({
            "type": "session_event",
            "activeSessionId": "s1",
            "event": { "type": "message_start", "message": prompt("go now") },
            "meta": { "sequence": SNAPSHOT_SEQUENCE },
        }),
      );
      write_json(&mut writer, &attach_data(id));
      stream_rest(&mut writer);
      continue;
    }
    write_json(
      &mut writer,
      &json!({
          "type": "response",
          "id": id,
          "command": command_type,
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
}

fn prompt(text: &str) -> Value {
  json!({ "role": "user", "content": text, "timestamp": 1 })
}

fn reply(words: usize) -> Value {
  json!({
      "role": "assistant",
      "content": [{ "type": "text", "text": WORDS[..words].join(" ") }],
      "api": "scripted",
      "provider": "scripted",
      "model": "faux-1",
      "usage": {
          "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 0,
          "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 },
      },
      "stopReason": "stop",
      "timestamp": 2,
  })
}

fn stream_rest(writer: &mut UnixStream) {
  let mut sequence = SNAPSHOT_SEQUENCE;
  let mut event = |payload: Value| {
    sequence += 1;
    json!({
        "type": "session_event",
        "activeSessionId": "s1",
        "event": payload,
        "meta": { "sequence": sequence },
    })
  };
  for words in SNAPSHOT_WORDS + 1..=WORDS.len() {
    write_json(
      writer,
      &event(json!({
          "type": "message_update",
          "message": reply(words),
          "assistantMessageEvent": {
              "type": "text_delta",
              "delta": format!(" {}", WORDS[words - 1]),
          },
      })),
    );
  }
  let end = event(json!({ "type": "message_end", "message": reply(WORDS.len()) }));
  write_json(writer, &end);
  write_json(writer, &event(json!({ "type": "turn_end" })));
  write_json(writer, &end);
  write_json(
    writer,
    &event(json!({ "type": "agent_end", "messages": [] })),
  );
  write_json(
    writer,
    &json!({
        "type": "session_event",
        "activeSessionId": "s1",
        "event": { "type": "message_start", "message": prompt("NEXTREQUEST") },
    }),
  );
}

fn attach_data(id: &str) -> Value {
  json!({
      "type": "response",
      "id": id,
      "command": "attach",
      "success": true,
      "data": {
          "activeSessionId": "s1",
          "snapshot": {
              "activeSessionId": "s1",
              "summary": { "id": "s1", "cwd": "/tmp" },
              "state": {
                  "sessionId": "sess-1",
                  "sessionName": "streaming session",
                  "isStreaming": true,
              },
              "messages": [
                  prompt("go now"),
                  reply(SNAPSHOT_WORDS),
              ],
              "lastEventSequence": SNAPSHOT_SEQUENCE,
          },
      },
  })
}

#[test]
fn an_attach_mid_reply_continues_the_partial_reply_in_place() {
  std::env::remove_var("TMUX");
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("tui.sock");
  let listener = UnixListener::bind(&socket).expect("bind mock socket");
  let handle = std::thread::spawn(move || serve(&listener));
  let runtime = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  let plan = HeadlessPlan {
    steps: vec![HeadlessStep::WaitRender {
      needle: "NEXTREQUEST".to_string(),
      timeout_ms: 10_000,
    }],
    width: 100,
    height: 30,
  };
  let outcome = runtime
    .block_on(run_interactive(options(socket), UiMode::Headless(plan)))
    .expect("interactive run");
  handle.join().expect("mock supervisor finished");
  let last = outcome.frames.last().expect("a rendered frame");
  assert_eq!(last.matches("go now").count(), 1, "{last}");
  assert!(last.contains("NEXTREQUEST"), "{last}");
  assert!(
    last.contains(&WORDS.join(" ")),
    "the finished reply never rendered:\n{last}"
  );
  assert_eq!(
    last.matches(WORDS[0]).count(),
    1,
    "the reply shows more than once:\n{last}"
  );
}
