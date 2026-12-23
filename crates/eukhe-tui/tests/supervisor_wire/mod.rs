// Test binaries use different subsets of these wire fixtures.
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use serde_json::{json, Value};

pub(super) fn write_json(writer: &mut UnixStream, value: &Value) {
  let mut line = serde_json::to_string(value).expect("serialize mock frame");
  line.push('\n');
  writer.write_all(line.as_bytes()).expect("write mock frame");
  writer.flush().expect("flush mock frame");
}

pub(super) fn hello(capabilities: Value) -> Value {
  let mut hello = json!({
      "type": "daemon_hello",
      "protocol": { "name": "eukhe.daemon", "version": 7 },
      "clientId": "mock",
  });
  hello["serverCapabilities"] = capabilities;
  hello
}

pub(super) fn write_line(writer: &mut UnixStream, value: &Value) {
  let mut line = serde_json::to_string(value).expect("serialize line");
  line.push('\n');
  writer.write_all(line.as_bytes()).expect("write");
  writer.flush().expect("flush");
}

pub(super) fn write_session_event(writer: &mut UnixStream, event: &Value) {
  write_json(
    writer,
    &json!({
        "type": "session_event",
        "activeSessionId": "s1",
        "event": event,
    }),
  );
}

pub(super) fn read_line(reader: &mut BufReader<UnixStream>) -> Option<String> {
  const QUIET_WINDOW_MS: u32 = 90;
  let mut quiet_windows: u32 = 0;
  let mut line = String::new();
  loop {
    match reader.read_line(&mut line) {
      Ok(0) => return None,
      Ok(_) if line.trim().is_empty() => {
        line.clear();
      }
      Ok(_) => return Some(line),
      Err(error)
        if matches!(
          error.kind(),
          std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        ) =>
      {
        quiet_windows += 1;
        if quiet_windows >= QUIET_WINDOW_MS {
          return None;
        }
        std::thread::sleep(Duration::from_millis(50));
        line.clear();
      }
      Err(_) => return None,
    }
  }
}

pub(super) fn respond(writer: &mut UnixStream, id: &str, command: &str, data: &Value) {
  write_line(
    writer,
    &json!({
        "id": id,
        "type": "response",
        "command": command,
        "success": true,
        "data": data,
    }),
  );
}

pub(super) fn respond_failure(writer: &mut UnixStream, id: &str, command: &str, error: &str) {
  write_line(
    writer,
    &json!({
        "id": id,
        "type": "response",
        "command": command,
        "success": false,
        "error": error,
    }),
  );
}

pub(super) fn assistant_message(text: &str) -> Value {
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
      "timestamp": 1,
  })
}
