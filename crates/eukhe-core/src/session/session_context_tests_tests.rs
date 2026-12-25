use super::build_session_context;
use super::parse_session_entries;
use eukhe_types::session::AgentMessage;

fn assistant_json(id: &str, parent: &str, model: &str, usage_in: u64) -> String {
  serde_json::json!({
            "type": "message",
            "id": id,
            "parentId": if parent == "null" { serde_json::Value::Null } else { serde_json::json!(parent) },
            "timestamp": "2024-01-01T00:00:00.000Z",
            "message": {
                "role": "assistant",
                "content": [],
                "api": "anthropic-messages",
                "provider": "anthropic",
                "model": model,
                "usage": {
                    "input": usage_in,
                    "output": 1,
                    "cacheRead": 0,
                    "cacheWrite": 0,
                    "totalTokens": usage_in,
                    "cost": { "input": usage_in, "output": 1, "cacheRead": 0, "cacheWrite": 0, "total": usage_in }
                },
                "stopReason": "stop",
                "timestamp": 0
            }
        })
        .to_string()
}

#[test]
fn context_walks_parent_chain() {
  let content = format!(
    r#"
{{"type":"session","id":"s","timestamp":"2024-01-01T00:00:00.000Z","cwd":"/w","version":3}}
{{"type":"message","id":"u1","parentId":null,"timestamp":"2024-01-01T00:00:01.000Z","message":{{"role":"user","content":[{{"type":"text","text":"hi"}}],"timestamp":0}}}}
{assistant_json}
{{"type":"thinking_level_change","id":"t1","parentId":"a1","timestamp":"2024-01-01T00:00:03.000Z","thinkingLevel":"high"}}
{{"type":"model_change","id":"m1","parentId":"t1","timestamp":"2024-01-01T00:00:04.000Z","provider":"openai","modelId":"gpt-x"}}
"#,
    assistant_json = assistant_json("a1", "u1", "claude-x", 10),
  );
  let entries = parse_session_entries(&content);
  let session_context = build_session_context(&entries, None);
  assert_eq!(session_context.thinking_level, "high");
  assert_eq!(
    session_context.model,
    Some(("openai".to_string(), "gpt-x".to_string()))
  );
  assert_eq!(session_context.messages.len(), 2);
  assert!(matches!(session_context.messages[0], AgentMessage::User(_)));
  assert!(matches!(
    session_context.messages[1],
    AgentMessage::Assistant(_)
  ));
}

#[test]
fn compaction_rebuilds_summary_first() {
  let content = String::from(
    r#"
{"type":"session","id":"s","timestamp":"2024-01-01T00:00:00.000Z","cwd":"/w","version":3}
{"type":"message","id":"u1","parentId":null,"timestamp":"2024-01-01T00:00:01.000Z","message":{"role":"user","content":"old","timestamp":0}}
{"type":"message","id":"u2","parentId":"u1","timestamp":"2024-01-01T00:00:02.000Z","message":{"role":"user","content":"kept","timestamp":0}}
{"type":"compaction","id":"c1","parentId":"u2","timestamp":"2024-01-01T00:00:03.000Z","summary":"the story so far","firstKeptEntryId":"u2","tokensBefore":1234}
{"type":"message","id":"u3","parentId":"c1","timestamp":"2024-01-01T00:00:04.000Z","message":{"role":"user","content":"after","timestamp":0}}
"#,
  );
  let entries = parse_session_entries(&content);
  let session_context = build_session_context(&entries, None);
  // Summary message, then kept message, then post-compaction message.
  assert_eq!(session_context.messages.len(), 3);
  match &session_context.messages[0] {
    AgentMessage::CompactionSummary(summary) => {
      assert_eq!(summary.summary, "the story so far");
      assert_eq!(summary.tokens_before, 1234);
      assert_eq!(summary.retained_message_count, Some(1));
    }
    AgentMessage::User(_)
    | AgentMessage::Assistant(_)
    | AgentMessage::ToolResult(_)
    | AgentMessage::BashExecution(_)
    | AgentMessage::Custom(_)
    | AgentMessage::BranchSummary(_) => panic!("expected compaction summary first"),
  }
  match &session_context.messages[2] {
    AgentMessage::User(user) => {
      assert_eq!(user.content.text(), "after");
    }
    AgentMessage::Assistant(_)
    | AgentMessage::ToolResult(_)
    | AgentMessage::BashExecution(_)
    | AgentMessage::Custom(_)
    | AgentMessage::BranchSummary(_)
    | AgentMessage::CompactionSummary(_) => panic!("expected final user message"),
  }
  // The retained pre-compaction message follows the summary.
  match &session_context.messages[1] {
    AgentMessage::User(user) => assert_eq!(user.content.text(), "kept"),
    AgentMessage::Assistant(_)
    | AgentMessage::ToolResult(_)
    | AgentMessage::BashExecution(_)
    | AgentMessage::Custom(_)
    | AgentMessage::BranchSummary(_)
    | AgentMessage::CompactionSummary(_) => panic!("expected retained user message"),
  }
}

#[test]
fn child_usage_attribution_folds_into_assistant() {
  let content = format!(
    r#"
{{"type":"session","id":"s","timestamp":"2024-01-01T00:00:00.000Z","cwd":"/w","version":3}}
{assistant}
{{"type":"child_usage_attributed","id":"c1","parentId":"a1","timestamp":"2024-01-01T00:00:02.000Z","targetId":"a1","origin":"spawn_task","childUsage":{{"input":50,"output":5,"cacheRead":0,"cacheWrite":0,"totalTokens":55,"cost":{{"input":50,"output":5,"cacheRead":0,"cacheWrite":0,"total":55}}}},"aggregateUsage":{{"input":100,"output":10,"cacheRead":0,"cacheWrite":0,"totalTokens":110,"cost":{{"input":100,"output":10,"cacheRead":0,"cacheWrite":0,"total":110}}}}}}
"#,
    assistant = assistant_json("a1", "null", "m", 10),
  );
  let entries = parse_session_entries(&content);
  // The folded usage replaces the stored one on replay.
  if let Some(eukhe_types::session::FileEntry::Message {
    message: AgentMessage::Assistant(assistant),
    ..
  }) = entries.iter().find(|entry| entry.id() == Some("a1"))
  {
    assert_eq!(assistant.usage.input, 100);
  } else {
    panic!("assistant entry missing");
  }
}
