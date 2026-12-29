use super::*;
use eukhe_ai::providers::faux::{
  faux_assistant_message, faux_tool_call, FauxAssistantMessageOptions,
};
use eukhe_types::pi_ai::{AssistantMessageEvent as Event, JsonObject, Partial};

fn active(scope: &str) -> Arc<Active> {
  let rule = Rule::parse(
    &json!({
        "name": "avoid", "description": "Avoid unsafe casts", "body": "Narrow the type first.",
        "scope": scope, "condition": "as any"
    })
    .to_string(),
  )
  .unwrap();
  Arc::new(Active {
    rules: vec![rule],
    previous: Vec::new(),
  })
}

#[test]
fn failover_resets_prose_and_thinking_is_independent() {
  let mut check = streaming(active("thinking"));
  let partial = Partial::new(faux_assistant_message(
    "",
    FauxAssistantMessageOptions::default(),
  ));
  let thinking = |delta: &str| Event::ThinkingDelta {
    content_index: 0,
    delta: delta.to_owned(),
    partial: partial.clone(),
  };
  assert!(check(&thinking("as ")).unwrap().is_none());
  assert!(check(&Event::Start {
    partial: partial.clone()
  })
  .unwrap()
  .is_none());
  assert!(check(&thinking("any")).unwrap().is_none());
  assert!(check(&Event::TextDelta {
    content_index: 1,
    delta: "as any".to_owned(),
    partial: partial.clone(),
  })
  .unwrap()
  .is_none());
  assert!(check(&thinking(" as ")).unwrap().is_none());
  assert!(check(&thinking("any")).unwrap().is_some());
}

#[test]
fn interleaved_calls_match_only_their_own_paths_and_payloads() {
  let mut check = streaming(active("tool:write(*.ts)"));
  let partial = Partial::new(faux_assistant_message(
    vec![
      faux_tool_call("write", JsonObject::new(), Some("a".to_owned())),
      faux_tool_call("write", JsonObject::new(), Some("b".to_owned())),
    ],
    FauxAssistantMessageOptions::default(),
  ));
  let mut send = |content_index, delta: &str| {
    check(&Event::ToolCallDelta {
      content_index,
      delta: delta.to_owned(),
      partial: partial.clone(),
    })
    .unwrap()
  };
  assert!(send(0, r#"{"path":"app.ts","content":"value as "#).is_none());
  assert!(send(1, r#"{"path":"notes.md","content":"value as any"}"#).is_none());
  assert!(send(0, r#"any"}"#).is_some());
}

#[test]
fn unfinished_paths_cannot_consume_the_language_rule() {
  for (name, field, key) in [
    ("read", "i", "path"),
    ("write", "content", "path"),
    ("write", "text", "filename"),
  ] {
    let mut check = streaming(active(&format!("tool:{name}(*.ts)")));
    let call = |path: &str| eukhe_types::pi_ai::ToolCall {
      id: "call".to_owned(),
      name: name.to_owned(),
      arguments: JsonObject::from_iter([
        (field.to_owned(), json!("value as any")),
        (key.to_owned(), json!(path)),
      ]),
      namespace: None,
      thought_signature: None,
    };
    let partial = Partial::new(faux_assistant_message(
      AssistantContentBlock::ToolCall(call("app.ts")),
      FauxAssistantMessageOptions::default(),
    ));
    let delta = |text: &str| Event::ToolCallDelta {
      content_index: 0,
      delta: text.to_owned(),
      partial: partial.clone(),
    };
    let end = |path| Event::ToolCallEnd {
      content_index: 0,
      tool_call: call(path),
      partial: partial.clone(),
    };
    let prefix = format!(r#"{{"{field}":"value as any","{key}":"app.ts"#);
    assert!(check(&delta(&prefix)).unwrap().is_none());
    assert!(check(&delta(r#".bak"}"#)).unwrap().is_none());
    assert!(check(&end("app.ts.bak")).unwrap().is_none());
    assert!(check(&delta(&prefix)).unwrap().is_none());
    assert!(check(&end("app.ts")).unwrap().is_some());
  }
}

#[tokio::test]
async fn final_only_calls_are_checked_but_question_prefilters_do_not_interrupt() {
  let message = faux_assistant_message(
    faux_tool_call(
      "write",
      JsonObject::from_iter([
        ("path".to_owned(), json!("main.ts")),
        ("content".to_owned(), json!("return value as any;")),
      ]),
      Some("call".to_owned()),
    ),
    FauxAssistantMessageOptions::default(),
  );
  let mut rules = active("tool:write(*.ts)");
  assert!(completed(Arc::clone(&rules))(&message)
    .await
    .unwrap()
    .is_some());
  Arc::get_mut(&mut rules).unwrap().rules[0].question =
    Some("Does it bypass type checking?".to_owned());
  assert!(completed(rules)(&message).await.unwrap().is_none());
}

/// The text a draft injects: the user message it feeds the next attempt.
fn injected_text(draft: &EntryDraft) -> String {
  use eukhe_ai::utils::text::MessageContent;
  let messages = draft
    .model
    .as_ref()
    .expect("an injection feeds the next attempt");
  let [eukhe_types::pi_ai::Message::System(system)] = messages.as_slice() else {
    panic!("an injection is one system message, got {}", messages.len());
  };
  system.content.content_text("\n").to_string()
}

/// The injected entry is the only trace a run leaves of why it stopped, so it names the
/// rule, the trigger that fired and the output it fired on.
#[test]
fn an_interruption_names_the_rule_trigger_and_output() {
  let draft = active("tool:edit(*.ts)")
    .partial(&[
      Output {
        scope: "tool:edit".to_owned(),
        path: Some("notes.md".to_owned()),
        content: "return value as any;".to_owned(),
      },
      Output {
        scope: "tool:edit".to_owned(),
        path: Some("src/app.ts".to_owned()),
        content: "return value as any;".to_owned(),
      },
    ])
    .unwrap()
    .expect("an interruption");
  let text = injected_text(&draft);
  assert!(text.contains(r#"rule="avoid""#), "{text}");
  assert!(text.contains(r#"trigger="as any""#), "{text}");
  assert!(
    text.contains(r#"where="tool:edit on src/app.ts""#),
    "{text}"
  );
  assert!(
    text.ends_with("Narrow the type first.\n</system-interrupt>"),
    "{text}"
  );
}

/// A prose interruption has no path, so it names the stream instead.
#[test]
fn a_prose_interruption_names_the_stream() {
  let draft = active("text")
    .partial(&[Output {
      scope: "text".to_owned(),
      path: None,
      content: "cast it as any here".to_owned(),
    }])
    .unwrap()
    .expect("an interruption");
  let text = injected_text(&draft);
  assert!(text.contains(r#"trigger="as any""#), "{text}");
  assert!(text.contains(r#"where="text""#), "{text}");
}
