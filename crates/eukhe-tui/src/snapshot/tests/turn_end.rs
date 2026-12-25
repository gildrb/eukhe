use super::*;
use crate::tool_card::ToolRun;

fn user(text: &str) -> Value {
  json!({ "role": "user", "content": text })
}

fn answer(text: &str) -> Value {
  json!({ "role": "assistant", "content": [{ "type": "text", "text": text }] })
}

fn tool_round() -> [Value; 2] {
  [
    json!({
        "role": "assistant",
        "content": [
            { "type": "text", "text": "listing" },
            { "type": "toolCall", "id": "c1", "name": "bash", "arguments": { "command": "ls" } },
        ],
        "stopReason": "toolUse",
    }),
    json!({
        "role": "toolResult",
        "toolCallId": "c1",
        "toolName": "bash",
        "content": [{ "type": "text", "text": "a b" }],
        "isError": false,
    }),
  ]
}

fn failed_attempt(error: &str) -> Value {
  json!({ "role": "assistant", "content": [], "stopReason": "error", "errorMessage": error })
}

fn outcome(success: bool, text: &str) -> Value {
  json!({
      "role": "custom",
      "customType": "provider_retry_outcome",
      "content": text,
      "display": true,
      "details": { "success": success, "attempts": 1, "finalError": "529 overloaded" },
  })
}

fn ended(messages: impl IntoIterator<Item = Value>) -> Vec<ChatEntry> {
  fold_transcript(&msgs(messages), TurnTail::Ended(None))
}

fn running(messages: impl IntoIterator<Item = Value>) -> Vec<ChatEntry> {
  fold_transcript(&msgs(messages), TurnTail::Running)
}

/// The entries with the tool cards' fold instants normalized: two folds
/// of the same transcript compare whole.
fn unclocked(mut entries: Vec<ChatEntry>, anchor: std::time::Instant) -> Vec<ChatEntry> {
  for entry in &mut entries {
    if let ChatEntry::Tool(card) = entry {
      match &mut card.run {
        ToolRun::Queued => {}
        ToolRun::Running { started_at } | ToolRun::Streaming { started_at, .. } => {
          *started_at = None;
        }
        ToolRun::Settled {
          started_at,
          ended_at,
          ..
        }
        | ToolRun::Aborted {
          started_at,
          ended_at,
          ..
        } => {
          *started_at = None;
          *ended_at = anchor;
        }
      }
    }
  }
  entries
}

#[test]
fn a_prompt_with_no_reply_and_no_run_folds_the_no_reply_row() {
  assert_eq!(
    ended([user("say hi")]),
    vec![
      ChatEntry::User {
        text: "say hi".to_string()
      },
      no_reply_row(),
    ]
  );
  assert_eq!(
    running([user("say hi")]),
    vec![ChatEntry::User {
      text: "say hi".to_string()
    }]
  );
}

#[test]
fn a_run_that_ended_after_a_tool_round_folds_the_no_reply_row() {
  let [call, result] = tool_round();
  let mut expected = running([user("list"), call.clone(), result.clone()]);
  expected.push(no_reply_row());
  let anchor = std::time::Instant::now();
  assert_eq!(
    unclocked(ended([user("list"), call, result]), anchor),
    unclocked(expected, anchor)
  );
}

#[test]
fn a_run_stopped_at_its_tool_round_cap_folds_the_cap_failure() {
  let cap = "The run stopped at its tool round cap: 250 rounds (maxToolRounds)";
  let [call, result] = tool_round();
  let mut expected = running([user("list"), call.clone(), result.clone()]);
  expected.push(failure_row(cap));
  let entries = fold_transcript(
    &msgs([user("list"), call, result]),
    TurnTail::Ended(Some(cap)),
  );
  let anchor = std::time::Instant::now();
  assert_eq!(unclocked(entries, anchor), unclocked(expected, anchor));
}

#[test]
fn a_tool_round_before_the_next_prompt_folds_no_row() {
  let [call, result] = tool_round();
  let entries = ended([user("list"), call, result, user("and now?"), answer("done")]);
  assert!(!entries.contains(&no_reply_row()), "entries: {entries:?}");
}

#[test]
fn a_blank_answer_folds_the_no_reply_row() {
  let blank = json!({ "role": "assistant", "content": [], "stopReason": "stop" });
  assert_eq!(
    ended([user("one"), blank, user("two"), answer("ok")]),
    vec![
      ChatEntry::User {
        text: "one".to_string()
      },
      no_reply_row(),
      ChatEntry::User {
        text: "two".to_string()
      },
      ChatEntry::Assistant(Box::new(AssistantMessage {
        blocks: vec![MessageBlock::Text("ok".to_string())],
        has_tool_calls: false,
        streaming: false,
        error: None,
        aborted: false,
      })),
    ]
  );
  let thinking = json!({
      "role": "assistant", "stopReason": "length",
      "content": [
          {"type": "thinking", "thinking": "working"},
          {"type": "text", "text": " \n"},
      ],
  });
  let rows = ended([user("one"), thinking]);
  assert_eq!(rows.last(), Some(&no_reply_row()));
}

#[test]
fn a_failure_with_tool_calls_folds_its_failure_row() {
  let failed_tools = json!({
      "role": "assistant",
      "content": [
          { "type": "toolCall", "id": "c1", "name": "bash", "arguments": { "command": "ls" } },
      ],
      "stopReason": "error",
      "errorMessage": "stream reset",
  });
  let mut expected = running([user("list"), failed_tools.clone()]);
  expected.push(failure_row("stream reset"));
  assert_eq!(ended([user("list"), failed_tools.clone()]), expected);

  let disclosed = outcome(
    false,
    "\u{26a0} Error: Retry failed after 1 attempts: stream reset",
  );
  assert_eq!(
    ended([user("list"), failed_tools.clone(), disclosed.clone()]),
    running([user("list"), failed_tools, disclosed])
  );
}

#[test]
fn a_recovered_episode_drops_its_attempts_before_the_answer() {
  let recovered = outcome(true, "Recovered after 1 retries: 529 overloaded");
  assert_eq!(
    ended([
      user("deploy"),
      failed_attempt("Error: 529 overloaded"),
      answer("deployed"),
      recovered.clone(),
    ]),
    ended([user("deploy"), answer("deployed"), recovered])
  );
}

#[test]
fn a_failed_reply_with_text_keeps_one_error() {
  let failed_text = json!({
      "role": "assistant",
      "content": [{ "type": "text", "text": "Here is the pl" }],
      "stopReason": "error",
      "errorMessage": "529 overloaded",
  });
  let disclosed = outcome(
    false,
    "\u{26a0} Error: Retry failed after 0 attempts: 529 overloaded",
  );
  assert_eq!(
    ended([user("plan"), failed_text, disclosed.clone()]),
    ended([user("plan"), answer("Here is the pl"), disclosed])
  );
}

fn used(mut message: Value, input: u64, cache_read: u64) -> Value {
  message["usage"] = json!({
      "input": input, "output": 10, "cacheRead": cache_read, "cacheWrite": 0, "totalTokens": 0,
      "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 },
  });
  message["timing"] = json!({ "firstTokenMs": 1, "lastTokenMs": 5 });
  message
}

fn footers(entries: &[ChatEntry]) -> Vec<String> {
  entries
    .iter()
    .filter_map(|entry| match entry {
      ChatEntry::TurnFooter(usage) => Some(usage.row_text()),
      _ => None,
    })
    .collect()
}

#[test]
fn a_turn_that_used_tokens_folds_its_footer_last() {
  let [call, mut result] = tool_round();
  result["isError"] = json!(true);
  let entries = ended([
    user("list"),
    used(call, 100, 300),
    result,
    used(answer("done"), 20, 380),
    user("again"),
    answer("ok"),
  ]);
  assert_eq!(
    footers(&entries),
    ["-- 1 tool, 1 failed - in 120 - out 20 - cache r 680 w 0 (85% hit)"]
  );
  let footer = entries
    .iter()
    .position(|entry| matches!(entry, ChatEntry::TurnFooter(_)))
    .expect("a footer");
  assert!(matches!(entries[footer + 1], ChatEntry::User { .. }));
}

#[test]
fn a_nonzero_exit_counts_as_failed_as_its_card_marks_it() {
  let [call, mut result] = tool_round();
  result["details"] =
    json!({ "version": "bash@1", "steps": [], "end": { "kind": "finished", "status": 2 } });
  let entries = ended([
    user("list"),
    used(call, 100, 0),
    result,
    used(answer("done"), 20, 0),
  ]);
  assert!(entries
    .iter()
    .any(|entry| matches!(entry, ChatEntry::Tool(card) if crate::tool_card::marks_failed(card))));
  assert_eq!(footers(&entries), ["-- 1 tool, 1 failed - in 120 - out 20"]);
}

#[test]
fn a_tool_round_before_the_next_prompt_carries_its_usage_on() {
  let [call, result] = tool_round();
  let entries = ended([
    user("list"),
    used(call, 100, 0),
    result,
    user("and now?"),
    used(answer("done"), 20, 0),
  ]);
  assert_eq!(footers(&entries), ["-- 1 tool - in 120 - out 20"]);
  assert!(matches!(entries.last(), Some(ChatEntry::TurnFooter(_))));
}

#[test]
fn the_open_turn_hands_its_usage_to_the_live_tally() {
  let [call, result] = tool_round();
  let mut partial = used(answer("do"), 7, 0);
  partial.as_object_mut().expect("object").remove("timing");
  let (entries, open) = fold_turns(
    &msgs([user("list"), used(call, 100, 0), result, partial]),
    TurnTail::Running,
  );
  assert_eq!(footers(&entries).len(), 0);
  assert_eq!(open.row_text(), "-- 1 tool - in 100 - out 10");
}
