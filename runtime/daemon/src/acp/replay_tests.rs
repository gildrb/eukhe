use super::*;
use serde_json::json;

#[test]
fn a_history_replays_as_the_live_shapes() {
  let messages = [
    json!({ "role": "user", "content": [{ "type": "text", "text": "List the files" }] }),
    json!({ "role": "assistant", "content": [
        { "type": "thinking", "thinking": "ls" },
        { "type": "toolCall", "id": "c1", "name": "bash", "arguments": { "script": "ls" } },
    ]}),
    json!({ "role": "toolResult", "toolCallId": "c1", "toolName": "bash",
                "content": [{ "type": "text", "text": "a.rs" }], "isError": false }),
    json!({ "role": "assistant", "content": [{ "type": "text", "text": "One file: a.rs" }] }),
    json!({ "role": "compactionSummary", "summary": "s" }),
  ];
  let frames: Vec<Value> = replay_updates(&messages, Path::new("/work"))
    .iter()
    .map(AcpSessionUpdate::to_bare_value)
    .collect();
  assert_eq!(
    frames,
    [
      json!({ "sessionUpdate": "user_message_chunk", "content": { "type": "text", "text": "List the files" } }),
      json!({ "sessionUpdate": "agent_thought_chunk", "messageId": "eukhe-history-1",
                    "content": { "type": "text", "text": "ls" } }),
      json!({ "sessionUpdate": "tool_call", "toolCallId": "c1", "title": "Run `ls`", "name": "bash",
                    "kind": "execute", "status": "in_progress", "rawInput": { "script": "ls", "command": "ls" } }),
      json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed",
                    "content": [{ "type": "content", "content": { "type": "text", "text": "a.rs" } }] }),
      json!({ "sessionUpdate": "agent_message_chunk", "messageId": "eukhe-history-3",
                    "content": { "type": "text", "text": "One file: a.rs" } }),
    ]
  );
}
