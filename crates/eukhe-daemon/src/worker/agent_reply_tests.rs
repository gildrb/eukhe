use super::*;

fn owed(id: &str) -> Value {
  json!({ "role": "custom", "customType": AGENT_REPLY_OWED_CUSTOM_TYPE, "display": false,
                "content": "", "details": { "id": id, "replyTo": "root" } })
}

fn user(text: &str) -> Value {
  json!({ "role": "user", "content": text })
}

fn assistant(text: &str, stop: &str) -> Value {
  json!({ "role": "assistant", "stopReason": stop,
                "content": [{ "type": "text", "text": text }] })
}

/// The latest owed reply's answer is the last stopped assistant text of
/// the run its input started: tool-use turns are not answers, and the
/// next input closes the window.
#[test]
fn the_answer_is_the_last_stop_text_before_the_next_input() {
  let reply = |id: &str| OwedReply {
    id: id.to_string(),
    reply_to: "root".to_string(),
  };
  let cases = [
    vec![],
    vec![owed("r1"), user("what number?")],
    vec![
      owed("r1"),
      user("what number?"),
      assistant("checking", "toolUse"),
      assistant("I reported 42.", "stop"),
      user("unrelated"),
      assistant("later answer", "stop"),
    ],
    vec![
      owed("r1"),
      user("old"),
      assistant("old answer", "stop"),
      owed("r2"),
      user("new"),
      assistant("  ", "stop"),
    ],
  ];
  assert_eq!(
    cases
      .iter()
      .map(|messages| latest_owed_reply(messages))
      .collect::<Vec<_>>(),
    vec![
      None,
      Some((reply("r1"), None)),
      Some((reply("r1"), Some("I reported 42.".to_string()))),
      Some((reply("r2"), None)),
    ]
  );
}
