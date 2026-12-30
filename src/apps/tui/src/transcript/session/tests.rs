use super::*;

#[test]
fn custom_message_entries_rejoin_and_decode() {
  let entry = |display: bool| FileEntry::CustomMessage {
    payload: eukhe_types::session::CustomMessageEntry {
      custom_type: "agent_message".to_string(),
      content: eukhe_types::ai::UserContent::Text(
        "[agent-message from child:lane]\n\nhi".to_string(),
      ),
      details: Some(serde_json::json!({
          "id": "agentmsg_t1",
          "message": "hi",
          "from": { "sessionName": "lane" },
          "fromRelationship": "child",
      })),
      display,
      rest: serde_json::Map::new(),
    },
    base: eukhe_types::session::EntryBase {
      id: Some("e1".to_string()),
      parent_id: None,
      timestamp: None,
      rest: serde_json::Map::new(),
    },
  };
  let items = entry_to_items(&entry(true));
  let [TranscriptItem::CustomRow { entry: chat_entry }] = items.as_slice() else {
    panic!("custom row: {items:?}");
  };
  match chat_entry {
    crate::transcript::chat::ChatEntry::AgentMessage(row) => {
      assert_eq!(row.counterpart, "lane");
      assert_eq!(row.message, "hi");
    }
    other => panic!("agent row: {other:?}"),
  }
  assert_eq!(entry_to_items(&entry(false)).len(), 0);
}

#[test]
fn a_skill_block_user_message_replays_as_the_card() {
  let entry = FileEntry::Message {
            message: AgentMessage::User(eukhe_types::ai::UserMessage {
                content: eukhe_types::ai::UserContent::Text(
                    "<skill name=\"lookup\" location=\"/s/SKILL.md\">\nRun one query.\n</skill>\n\nfind parity tuis"
                        .to_string(),
                ),
                timestamp: 1,
                rest: serde_json::Map::new(),
            }),
            base: eukhe_types::session::EntryBase {
                id: Some("e1".to_string()),
                parent_id: None,
                timestamp: None,
                rest: serde_json::Map::new(),
            },
        };
  let items = entry_to_items(&entry);
  let [TranscriptItem::CustomRow { entry: card }, TranscriptItem::CustomRow { entry: args }] =
    items.as_slice()
  else {
    panic!("skill items: {items:?}");
  };
  match card {
    crate::transcript::chat::ChatEntry::SkillInvocation(row) => {
      assert_eq!(row.name, "lookup");
      assert_eq!(row.content, "Run one query.");
    }
    other => panic!("card: {other:?}"),
  }
  assert_eq!(
    args,
    &crate::transcript::chat::ChatEntry::User {
      text: "find parity tuis".to_string()
    }
  );
}

#[test]
fn replay_keeps_thinking_blocks_and_tool_flags() {
  let line = r#"{"type":"message","message":{"role":"assistant","content":[{"type":"thinking","thinking":"probe the replay trace","thinkingSignature":"sig-1"},{"type":"text","text":"body after thinking"},{"type":"toolCall","id":"toolu_1","name":"bash","arguments":{"command":"ls"}}],"api":"openai-completions","provider":"local-inference","model":"m","usage":{"input":1,"output":1,"cacheRead":0,"cacheWrite":0,"totalTokens":2,"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"total":0}},"stopReason":"toolUse","timestamp":1},"id":"e1"}"#;
  let entries = parse_jsonl(line).unwrap();
  let items = entry_to_items(&entries[0]);
  let [TranscriptItem::Assistant {
    blocks,
    has_tool_calls,
  }, TranscriptItem::ToolCall { name, .. }] = items.as_slice()
  else {
    panic!("replay items: {items:?}");
  };
  assert_eq!(
    blocks,
    &vec![
      crate::transcript::chat::MessageBlock::Thinking("probe the replay trace".to_string()),
      crate::transcript::chat::MessageBlock::Text("body after thinking".to_string()),
    ]
  );
  assert!(has_tool_calls);
  assert_eq!(name, "bash");
}

#[test]
fn thinking_signature_round_trips_through_the_file_entry() {
  let line = r#"{"type":"message","message":{"role":"assistant","content":[{"type":"thinking","thinking":"keep my signature","thinkingSignature":"sig-abc","redacted":false},{"type":"text","text":"done"}],"api":"openai-completions","provider":"local-inference","model":"m","usage":{"input":1,"output":1,"cacheRead":0,"cacheWrite":0,"totalTokens":2,"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"total":0}},"stopReason":"stop","timestamp":1},"id":"e1"}"#;
  let entries = parse_jsonl(line).unwrap();
  let wire = serde_json::to_string(&entries[0]).unwrap();
  let reloaded: FileEntry = serde_json::from_str(&wire).unwrap();
  let rewire = serde_json::to_string(&reloaded).unwrap();
  let FileEntry::Message { message, .. } = reloaded else {
    panic!("reloaded: {reloaded:?}");
  };
  let AgentMessage::Assistant(assistant) = message else {
    panic!("message: {message:?}");
  };
  let thinking = assistant
    .content
    .iter()
    .find_map(|block| {
      if let eukhe_types::ai::AssistantContentBlock::Thinking(t) = block {
        Some(t)
      } else {
        None
      }
    })
    .expect("thinking block survives the round-trip");
  assert_eq!(thinking.thinking.as_ref(), "keep my signature");
  assert_eq!(thinking.thinking_signature.as_deref(), Some("sig-abc"));
  assert!(
    rewire.contains("\"thinkingSignature\":\"sig-abc\""),
    "wire: {rewire}"
  );
}

#[test]
fn loads_real_session() {
  let dir = std::path::Path::new("/home/ubuntu/.eukhe/sessions");
  if !dir.is_dir() {
    return; // sandbox without agent state
  }
  let mut loaded = 0;
  for entry in std::fs::read_dir(dir).unwrap().flatten() {
    let path = entry.path();
    if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
      continue;
    }
    if let Ok(raw) = std::fs::read_to_string(&path) {
      if parse_jsonl(&raw).is_ok() {
        loaded += 1;
      }
    }
  }
  assert!(loaded > 0, "no sessions parsed");
}
