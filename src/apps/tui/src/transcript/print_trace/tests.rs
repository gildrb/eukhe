use serde_json::{json, Value};

use super::*;

fn usage(input: u64, output: u64, cache_read: u64, cache_write: u64) -> Value {
  json!({
      "input": input, "output": output, "cacheRead": cache_read, "cacheWrite": cache_write,
      "totalTokens": input + output + cache_read + cache_write,
      "cost": { "input": 0.0, "output": 0.0, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.0 },
  })
}

fn assistant(content: &Value, usage: &Value, stop: &str) -> Value {
  json!({
      "role": "assistant", "content": content, "api": "anthropic-messages",
      "provider": "anthropic", "model": "claude-sonnet-4-5", "usage": usage,
      "stopReason": stop, "timestamp": 1,
  })
}

fn tool(id: &str, name: &str, args: &Value, output: &str, is_error: bool) -> [Value; 2] {
  [
    json!({ "type": "tool_execution_start", "toolCallId": id, "toolName": name, "args": args }),
    json!({ "type": "tool_execution_end", "toolCallId": id, "toolName": name,
                "result": { "content": [{ "type": "text", "text": output }] }, "isError": is_error }),
  ]
}

/// The audit's mock turn (section 2a): a reminder, thinking, three
/// tool calls (the last one failing), then thinking and the answer.
fn mock_turn() -> Vec<SessionEvent> {
  let reminder = json!({ "role": "custom", "customType": "director_continuation",
            "display": false, "timestamp": 1,
            "content": "<system-reminder>Run the tests before you answer.</system-reminder>" });
  let first = json!([
      { "type": "thinking", "thinking": "The user wants the greeting fixed. First read `src/hello.rs` to see what it prints.\n\nThen patch the string and run the tests." },
      { "type": "text", "text": "Reading the file, then patching it." },
      { "type": "toolCall", "id": "tc-read", "name": "read", "arguments": { "path": "src/hello.rs" } },
      { "type": "toolCall", "id": "tc-edit", "name": "edit", "arguments": { "input": "[src/hello.rs#AB12]\nPUT 2.=2:\n+    println!(\"Hello, world!\");" } },
      { "type": "toolCall", "id": "tc-test", "name": "bash", "arguments": { "script": "cargo test -q" } },
  ]);
  let last = json!([
      { "type": "thinking", "thinking": "The compile error is in a different file, unrelated to my patch. Report it." },
      { "type": "text", "text": "Fixed the greeting in `src/hello.rs`." },
  ]);
  let mut events = vec![
    json!({ "type": "agent_start" }),
    json!({ "type": "turn_start" }),
    json!({ "type": "message_start", "message": { "role": "user", "content": "fix the greeting in hello.rs", "timestamp": 1 } }),
    json!({ "type": "message_start", "message": reminder }),
    json!({ "type": "message_end", "message": reminder }),
    json!({ "type": "message_start", "message": assistant(&json!([]), &usage(1840, 212, 38912, 2048), "toolUse"), "assistantMessageEvent": { "type": "start" } }),
    json!({ "type": "message_update", "message": assistant(&first, &usage(1840, 212, 38912, 2048), "toolUse"), "assistantMessageEvent": { "type": "text_delta", "delta": "Reading" } }),
    json!({ "type": "message_end", "message": assistant(&first, &usage(1840, 212, 38912, 2048), "toolUse") }),
  ];
  events.extend(tool("tc-read", "read", &json!({ "path": "src/hello.rs" }),
            "[src/hello.rs#AB12]\n1:fn greet() {\n2:    println!(\"Helo world\");\n3:}\n4:\n5:fn main() { greet(); }", false));
  events.extend(tool(
    "tc-edit",
    "edit",
    &json!({ "input": "[src/hello.rs#AB12]\nPUT 2.=2:\n+    println!(\"Hello, world!\");" }),
    "[src/hello.rs#CD34]\n1:fn greet() {\n2:    println!(\"Hello, world!\");\n3:}",
    false,
  ));
  events.extend(tool("tc-test", "bash", &json!({ "script": "cargo test -q" }),
            "error[E0425]: cannot find function `greet2` in this scope\n --> src/main.rs:9:5\nerror: could not compile `demo` (bin \"demo\") due to 1 previous error", true));
  events.extend([
            json!({ "type": "message_start", "message": assistant(&json!([]), &usage(96, 140, 41200, 0), "stop"), "assistantMessageEvent": { "type": "start" } }),
            json!({ "type": "message_end", "message": assistant(&last, &usage(96, 140, 41200, 0), "stop") }),
            json!({ "type": "turn_end" }),
            json!({ "type": "agent_end", "messages": [] }),
        ]);
  events
    .into_iter()
    .map(|event| serde_json::from_value(event).expect("a session event"))
    .collect()
}

/// The trace's lines.
fn trace(width: usize) -> Vec<String> {
  let mut trace = PrintTrace::new(width);
  let mut lines: Vec<String> = mock_turn()
    .iter()
    .flat_map(|event| trace.push(event))
    .collect();
  lines.extend(trace.finish());
  lines
}

#[test]
fn the_mock_turn_traces_its_steps_then_its_footer() {
  let lines = trace(100);
  let position = |prefix: &str| {
    lines
      .iter()
      .position(|line| line.trim_start().starts_with(prefix))
      .unwrap_or_else(|| panic!("no {prefix:?} line in {lines:#?}"))
  };
  let order = [
    position("+ thinking: The user"),
    position("ok read "),
    position("ok edit "),
    position("x  bash "),
    position("+ thinking: The compile"),
    position("-- "),
  ];
  assert!(order.is_sorted(), "{order:?} in {lines:#?}");
  assert_eq!(
    lines[order[0]],
    "   + thinking: The user wants the greeting fixed."
  );
  assert_eq!(
    lines[order[4]],
    "   + thinking: The compile error is in a different file, unrelated to my patch."
  );
  assert_eq!(
    lines[order[5]..],
    [
      "   -- 3 tools, 1 failed - in 1.9k - out 352 - cache r 80.1k w 2.0k (95% hit)",
      "",
    ]
  );
  assert!(
    lines
      .iter()
      .all(|line| line.is_ascii() && line.len() <= 100),
    "{lines:#?}"
  );
}

#[test]
fn a_streamed_update_settles_no_line() {
  let mut trace = PrintTrace::new(100);
  let lines: Vec<String> = mock_turn()
    .iter()
    .filter(|event| matches!(event, SessionEvent::MessageUpdate { .. }))
    .flat_map(|event| trace.push(event))
    .collect();
  assert!(lines.is_empty(), "{lines:#?}");
  assert_eq!(trace.finish().len(), 0);
}
