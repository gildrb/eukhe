use serde_json::json;

use super::*;

fn text(message: &Message) -> &str {
  match message {
    Message::User(UserMessage {
      content: UserContent::Blocks(blocks),
      ..
    }) => match blocks.as_slice() {
      [UserContentBlock::Text(text)] => &text.text,
      other => panic!("one text block expected: {other:?}"),
    },
    other => panic!("user blocks expected: {other:?}"),
  }
}

#[test]
fn custom_entries_reach_the_model_unless_display_only() {
  let draft = custom_entry_draft(
    "agent_message",
    UserContent::Text("[agent-message from x] hi".to_owned()),
    true,
    Some(json!({"from": "x"})),
    7,
  )
  .expect("draft");
  assert_eq!(draft.kind, "eukhe.custom");
  let model = draft.model.expect("model");
  assert_eq!(text(&model[0]), "[agent-message from x] hi");
  assert_eq!(
    serde_json::to_value(draft.data.expect("data")).expect("json"),
    json!({"customType": "agent_message", "display": true, "details": {"from": "x"}})
  );

  let shown = custom_entry_draft(
    COMPACTION_OUTCOME_CUSTOM_TYPE,
    UserContent::Text("compacted".to_owned()),
    true,
    None,
    7,
  )
  .expect("draft");
  assert_eq!(shown.model, None);
  assert_eq!(
    serde_json::to_value(shown.data.expect("data")).expect("json"),
    json!({"customType": COMPACTION_OUTCOME_CUSTOM_TYPE, "content": "compacted", "display": true})
  );
}

#[test]
fn bash_entries_render_the_old_llm_text() {
  let data = BashEntryData {
    command: "cargo test".to_owned(),
    output: "ok".to_owned(),
    exit_code: Some(1),
    cancelled: false,
    omitted: None,
    artifact: None,
    exclude_from_context: None,
  };
  let draft = bash_entry_draft(data.clone(), 3).expect("draft");
  assert_eq!(draft.kind, "eukhe.bash");
  assert_eq!(
    text(&draft.model.expect("model")[0]),
    "Ran `cargo test`\n```\nok\n```\n\nCommand exited with code 1"
  );
  assert_eq!(
    serde_json::to_value(draft.data.expect("data")).expect("json"),
    json!({"command": "cargo test", "output": "ok", "exitCode": 1, "cancelled": false})
  );
  let excluded = bash_entry_draft(
    BashEntryData {
      exclude_from_context: Some(true),
      ..data
    },
    3,
  )
  .expect("draft");
  assert_eq!(excluded.model, None);
}
