use super::*;

#[test]
fn entry_ids_parse_from_strings_and_numbers() {
  assert_eq!(parse_entry_id(&json!("12")), Some(EntryId::from_number(12)));
  assert_eq!(parse_entry_id(&json!(7)), Some(EntryId::from_number(7)));
  assert_eq!(parse_entry_id(&json!("nope")), None);
  assert_eq!(parse_entry_id(&Value::Null), None);
}

#[test]
fn message_stats_count_roles_and_usage() {
  let messages = vec![
    json!({ "role": "user", "content": "hi" }),
    json!({
        "role": "assistant",
        "content": [
            { "type": "text", "text": "x" },
            { "type": "toolCall", "id": "c", "name": "t", "arguments": {} },
        ],
        "usage": {
            "input": 10, "output": 5, "cacheRead": 2, "cacheWrite": 1,
            "cost": { "total": 0.5 },
        },
    }),
    json!({ "role": "toolResult", "content": [] }),
    json!({ "role": "custom", "content": "row" }),
  ];
  assert_eq!(
    crate::session_stats::totals(None, "live", &message_stats(messages)),
    json!({
        "sessionFile": null,
        "sessionId": "live",
        "userMessages": 1,
        "assistantMessages": 1,
        "toolCalls": 1,
        "toolResults": 1,
        "totalMessages": 2,
        "tokens": {
            "input": 10, "output": 5, "cacheRead": 2, "cacheWrite": 1, "total": 18,
        },
        "cost": 0.5,
    })
  );
}
