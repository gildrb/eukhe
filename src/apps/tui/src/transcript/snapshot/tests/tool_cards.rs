use super::*;
use crate::transcript::tool_card::ToolRun;

#[test]
fn unnamed_streamed_tool_call_renders_code_once_named() {
  let mut view = test_view();
  apply_streamed_tool_card(&mut view, "call-1", "", &json!({ "code": "fibonacci(23)" }));
  assert!(
    card_of(&view).is_none(),
    "a call without a streamed name renders no card yet"
  );
  apply_streamed_tool_card(
    &mut view,
    "call-1",
    "python",
    &json!({ "code": "fibonacci(23)" }),
  );
  let card = card_of(&view).expect("the named frame creates the card");
  assert_eq!(card.name, crate::transcript::tool_card::ToolName::Python);
  assert!(card.args.get("code").is_some(), "args stream into the card");
  let rows = rendered_card_text(&view);
  assert!(
    rows
      .iter()
      .any(|row| row.contains("python") && row.contains("fibonacci(23)")),
    "the python card renders the code preview: {rows:?}"
  );
  assert!(
    rows
      .iter()
      .all(|row| !row.contains("\"code\"") && !row.contains('{')),
    "the raw arguments JSON must not render: {rows:?}"
  );
}

#[test]
fn failed_frame_sweep_settles_pending_tool_cards() {
  let mut view = test_view();
  apply_streamed_tool_card(
    &mut view,
    "call-1",
    "bash",
    &json!({ "command": "sleep 10" }),
  );
  apply_tool_execution_start(&mut view, "call-1", "bash", Value::Null);
  let mut pending = std::collections::HashSet::from(["call-1".to_string()]);
  let mut aborted = std::collections::HashSet::new();
  settle_pending_tool_cards(
    &mut view,
    &mut pending,
    &mut aborted,
    "Operation aborted - 3s",
  );
  assert!(pending.is_empty(), "the sweep drains the pending set");
  assert_eq!(
    aborted,
    std::collections::HashSet::from(["call-1".to_string()]),
    "the sweep records the settled ids"
  );
  let card = card_of(&view).expect("the streamed card");
  let ToolRun::Aborted {
    started_at,
    ended_at: _,
    result,
  } = &card.run
  else {
    panic!("the settled card flags the abort");
  };
  assert!(started_at.is_some(), "the abort keeps the start stamp");
  assert!(result.is_error, "the settle result is an error");
  assert_eq!(result.text_output(false), "Operation aborted - 3s");
}

#[test]
fn reused_id_after_abort_re_arms_as_a_fresh_card() {
  let mut view = test_view();
  apply_streamed_tool_card(
    &mut view,
    "call-1",
    "bash",
    &json!({ "command": "sleep 10" }),
  );
  apply_tool_execution_start(&mut view, "call-1", "bash", Value::Null);
  let mut pending = std::collections::HashSet::from(["call-1".to_string()]);
  let mut aborted = std::collections::HashSet::new();
  settle_pending_tool_cards(
    &mut view,
    &mut pending,
    &mut aborted,
    "Operation aborted - 3s",
  );
  let settled = cards_of(&view);
  apply_streamed_tool_card(
    &mut view,
    "call-1",
    "bash",
    &json!({ "command": "echo ready" }),
  );
  let cards = cards_of(&view);
  assert_eq!(cards.len(), 2, "two cards: {cards:?}");
  assert!(
    matches!(&cards[0].run, ToolRun::Aborted { .. }),
    "the old card keeps its abort"
  );
  assert_eq!(
    cards[0]
      .result()
      .expect("the settle result")
      .text_output(false),
    "Operation aborted - 3s"
  );
  assert!(
    matches!(&cards[1].run, ToolRun::Queued),
    "the new card starts fresh"
  );
  assert!(cards[1].result().is_none(), "the new card has no result");
  assert_eq!(cards[1].args.get("command"), Some(&json!("echo ready")));
  apply_tool_execution_start(&mut view, "call-1", "bash", Value::Null);
  let cards = cards_of(&view);
  assert_eq!(cards[0], settled[0], "the settled card is untouched");
  assert!(
    matches!(
      &cards[1].run,
      ToolRun::Running {
        started_at: Some(_)
      }
    ),
    "the fresh card runs"
  );
}

#[test]
fn sweep_settles_the_re_armed_card_not_the_settled_one() {
  let mut view = test_view();
  apply_streamed_tool_card(
    &mut view,
    "call-1",
    "bash",
    &json!({ "command": "sleep 10" }),
  );
  let mut pending = std::collections::HashSet::from(["call-1".to_string()]);
  let mut aborted = std::collections::HashSet::new();
  settle_pending_tool_cards(
    &mut view,
    &mut pending,
    &mut aborted,
    "Operation aborted - 3s",
  );
  apply_streamed_tool_card(
    &mut view,
    "call-1",
    "bash",
    &json!({ "command": "echo ready" }),
  );
  let mut pending = std::collections::HashSet::from(["call-1".to_string()]);
  let mut aborted = std::collections::HashSet::new();
  settle_pending_tool_cards(
    &mut view,
    &mut pending,
    &mut aborted,
    "Aborted after 1 retry attempt - 8s",
  );
  let cards = cards_of(&view);
  assert_eq!(cards.len(), 2, "two cards: {cards:?}");
  assert_eq!(
    cards[0]
      .result()
      .expect("the first settle")
      .text_output(false),
    "Operation aborted - 3s",
    "the older card keeps its own sweep result"
  );
  assert!(
    matches!(&cards[1].run, ToolRun::Aborted { .. }),
    "the re-armed card settled"
  );
  assert_eq!(
    cards[1]
      .result()
      .expect("the second settle")
      .text_output(false),
    "Aborted after 1 retry attempt - 8s"
  );
}

#[test]
fn existing_card_refreshes_name_and_args_from_latest_frame() {
  let mut view = test_view();
  view.push_entry(ChatEntry::Tool(Box::new(ToolCallCard {
    id: "call-1".into(),
    name: crate::transcript::tool_card::ToolName::default(),
    args: Value::Null,
    ..Default::default()
  })));
  apply_streamed_tool_card(&mut view, "call-1", "python", &json!({ "code": "x = 1" }));
  let card = card_of(&view).expect("the streamed frame finds the card");
  assert_eq!(card.name, crate::transcript::tool_card::ToolName::Python);
  assert_eq!(card.args.get("code"), Some(&json!("x = 1")));
}

#[test]
fn tool_execution_start_reports_the_tool_name() {
  let mut view = test_view();
  view.push_entry(ChatEntry::Tool(Box::new(ToolCallCard {
    id: "call-1".into(),
    name: crate::transcript::tool_card::ToolName::default(),
    args: Value::Null,
    ..Default::default()
  })));
  apply_tool_execution_start(
    &mut view,
    "call-1",
    "python",
    json!({ "code": "print('hi')" }),
  );
  let card = card_of(&view).expect("the start event finds the card");
  assert_eq!(card.name, crate::transcript::tool_card::ToolName::Python);
  assert!(
    matches!(
      &card.run,
      ToolRun::Running {
        started_at: Some(_)
      }
    ),
    "the start event marks execution started"
  );

  let mut fresh = test_view();
  apply_tool_execution_start(
    &mut fresh,
    "call-2",
    "python",
    json!({ "code": "fibonacci(23)" }),
  );
  let rows = rendered_card_text(&fresh);
  assert!(
    rows
      .iter()
      .any(|row| row.contains("python") && row.contains("fibonacci(23)")),
    "a card created from the start event renders the code preview: {rows:?}"
  );
}

#[test]
fn an_unmatched_replay_result_keeps_its_standalone_card() {
  let mut rebuilt = Reconstructed::default();
  rebuilt.push_message(&msg(json!({
      "role": "user",
      "content": "run it",
  })));
  rebuilt.push_message(&msg(json!({
      "role": "toolResult",
      "toolCallId": "orphan",
      "toolName": "bash",
      "content": [{ "type": "text", "text": "orphan output" }],
      "isError": false,
      "timestamp": 123,
  })));
  assert_eq!(rebuilt.chat.len(), 2, "the orphan card lands");
  match &rebuilt.chat[1] {
    ChatEntry::Tool(card) => {
      assert_eq!(card.id, "orphan");
      assert_eq!(card.name, crate::transcript::tool_card::ToolName::Bash);
      assert!(
        card.result().is_some(),
        "the orphan keeps its own result card"
      );
    }
    other => panic!("the orphan is a card: {other:?}"),
  }
}

#[test]
fn a_bulk_replay_never_drops_an_orphan_result() {
  let chat = transcript_to_entries(&[
    msg(json!({
        "role": "user",
        "content": "run it",
    })),
    msg(json!({
        "role": "toolResult",
        "toolCallId": "orphan",
        "toolName": "bash",
        "content": [{ "type": "text", "text": "orphan output" }],
        "isError": false,
        "timestamp": 123,
    })),
  ]);
  assert_eq!(chat.len(), 2, "the orphan card lands in the bulk path");
  match &chat[1] {
    ChatEntry::Tool(card) => {
      assert_eq!(card.id, "orphan");
      assert_eq!(card.name, crate::transcript::tool_card::ToolName::Bash);
      assert!(
        card.result().is_some(),
        "the bulk orphan keeps its own card"
      );
    }
    other => panic!("the orphan is a card: {other:?}"),
  }
}

#[test]
fn a_bulk_replay_settles_the_last_pending_card_for_a_reused_id() {
  let chat = transcript_to_entries(&[
    msg(json!({
        "role": "assistant",
        "content": [
            { "type": "text", "text": "calling twice" },
            { "type": "toolCall", "id": "dup", "name": "python", "arguments": {"code": "1"} },
        ],
        "timestamp": 1,
    })),
    msg(json!({
        "role": "assistant",
        "content": [
            { "type": "text", "text": "again" },
            { "type": "toolCall", "id": "dup", "name": "python", "arguments": {"code": "2"} },
        ],
        "timestamp": 2,
    })),
    msg(json!({
        "role": "toolResult",
        "toolCallId": "dup",
        "toolName": "python",
        "content": [{ "type": "text", "text": "the second run" }],
        "isError": false,
        "timestamp": 3,
    })),
  ]);
  let cards: Vec<&crate::transcript::chat::ToolCallCard> = chat
    .iter()
    .filter_map(|entry| match entry {
      ChatEntry::Tool(card) => Some(card.as_ref()),
      _ => None,
    })
    .collect();
  assert_eq!(cards.len(), 2, "two cards for the reused id: {chat:?}");
  assert!(cards[0].result().is_none(), "the first stays pending");
  let settled = cards[1].result().expect("the LAST card settled");
  assert_eq!(
    settled.content,
    vec![json!({ "type": "text", "text": "the second run" })]
  );
}

#[test]
fn an_interleaved_replay_pairs_results_in_arrival_order() {
  let chat = transcript_to_entries(&[
    msg(json!({
        "role": "assistant",
        "content": [
            { "type": "text", "text": "first" },
            { "type": "toolCall", "id": "dup", "name": "python", "arguments": {"code": "1"} },
        ],
        "timestamp": 1,
    })),
    msg(json!({
        "role": "toolResult",
        "toolCallId": "dup",
        "toolName": "python",
        "content": [{ "type": "text", "text": "the first run" }],
        "isError": false,
        "timestamp": 2,
    })),
    msg(json!({
        "role": "assistant",
        "content": [
            { "type": "text", "text": "second" },
            { "type": "toolCall", "id": "dup", "name": "python", "arguments": {"code": "2"} },
        ],
        "timestamp": 3,
    })),
    msg(json!({
        "role": "toolResult",
        "toolCallId": "dup",
        "toolName": "python",
        "content": [{ "type": "text", "text": "the second run" }],
        "isError": false,
        "timestamp": 4,
    })),
  ]);
  let cards: Vec<&crate::transcript::chat::ToolCallCard> = chat
    .iter()
    .filter_map(|entry| match entry {
      ChatEntry::Tool(card) => Some(card.as_ref()),
      _ => None,
    })
    .collect();
  assert_eq!(cards.len(), 2, "two cards: {chat:?}");
  assert_eq!(
    cards[0]
      .result()
      .and_then(|result| result.content.first())
      .and_then(|block| block.get("text"))
      .and_then(Value::as_str),
    Some("the first run"),
    "the FIRST call kept its own result"
  );
  assert_eq!(
    cards[1]
      .result()
      .and_then(|result| result.content.first())
      .and_then(|block| block.get("text"))
      .and_then(Value::as_str),
    Some("the second run"),
    "the SECOND call kept its own result"
  );
}

#[test]
fn an_orphan_result_keeps_its_wire_position() {
  let chat = transcript_to_entries(&[
    msg(json!({
        "role": "user",
        "content": "before",
        "timestamp": 1,
    })),
    msg(json!({
        "role": "toolResult",
        "toolCallId": "orphan",
        "toolName": "bash",
        "content": [{ "type": "text", "text": "orphan output" }],
        "isError": false,
        "timestamp": 2,
    })),
    msg(json!({
        "role": "user",
        "content": "after",
        "timestamp": 3,
    })),
  ]);
  assert_eq!(chat.len(), 3, "the orphan card sits between: {chat:?}");
  match &chat[1] {
    ChatEntry::Tool(card) => assert!(card.result().is_some()),
    other => panic!("the orphan sits at its wire position: {other:?}"),
  }
  assert!(matches!(&chat[2], ChatEntry::User { text } if text == "after"));
}

#[test]
fn a_leftover_settle_keeps_its_own_orphan_card() {
  let chat = transcript_to_entries(&[
    msg(json!({
        "role": "assistant",
        "content": [
            { "type": "text", "text": "first" },
            { "type": "toolCall", "id": "dup", "name": "python", "arguments": {"code": "1"} },
        ],
        "timestamp": 1,
    })),
    msg(json!({
        "role": "toolResult",
        "toolCallId": "dup",
        "toolName": "python",
        "content": [{ "type": "text", "text": "the first run" }],
        "isError": false,
        "timestamp": 2,
    })),
    msg(json!({
        "role": "toolResult",
        "toolCallId": "dup",
        "toolName": "python",
        "content": [{ "type": "text", "text": "the leftover" }],
        "isError": false,
        "timestamp": 3,
    })),
    msg(json!({
        "role": "assistant",
        "content": [
            { "type": "text", "text": "second" },
            { "type": "toolCall", "id": "dup", "name": "python", "arguments": {"code": "2"} },
        ],
        "timestamp": 4,
    })),
  ]);
  let cards: Vec<&crate::transcript::chat::ToolCallCard> = chat
    .iter()
    .filter_map(|entry| match entry {
      ChatEntry::Tool(card) => Some(card.as_ref()),
      _ => None,
    })
    .collect();
  assert_eq!(
    cards.len(),
    3,
    "the call, the leftover's orphan, and the later call: {chat:?}"
  );
  assert_eq!(
    cards[0]
      .result()
      .and_then(|result| result.content.first())
      .and_then(|block| block.get("text"))
      .and_then(Value::as_str),
    Some("the first run"),
    "the FIRST call kept its own result"
  );
  let leftover = cards[1];
  assert_eq!(leftover.id, "dup");
  assert!(
    leftover.result().is_some(),
    "the leftover keeps its own orphan card"
  );
  assert_eq!(
    leftover
      .result()
      .and_then(|result| result.content.first())
      .and_then(|block| block.get("text"))
      .and_then(Value::as_str),
    Some("the leftover")
  );
  let second_call = chat.iter().rev().find_map(|entry| match entry {
    ChatEntry::Tool(card) if card.result().is_none() => Some(card.as_ref()),
    _ => None,
  });
  let Some(second) = second_call else {
    panic!("the second call: {chat:?}")
  };
  assert!(
    second.result().is_none(),
    "the later invocation stays pending"
  );
}
