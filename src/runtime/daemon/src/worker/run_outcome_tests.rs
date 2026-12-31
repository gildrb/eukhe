use super::*;
use eukhe_types::pi_ai::{AssistantMessageDiagnostic, JsonObject};
use serde_json::json;

fn assistant(stop_reason: &str, extra: serde_json::Value) -> AssistantMessage {
  let mut message = json!({
      "role": "assistant",
      "content": [{ "type": "text", "text": "The full check is running." }],
      "api": "anthropic-messages",
      "provider": "anthropic",
      "model": "claude",
      "usage": {
          "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 0,
          "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 },
      },
      "stopReason": stop_reason,
      "timestamp": 1,
  });
  if let (Some(message), serde_json::Value::Object(extra)) = (message.as_object_mut(), extra) {
    message.extend(extra);
  }
  serde_json::from_value(message).expect("an assistant message")
}

#[test]
fn empty_and_blank_answers_keep_distinct_previews() {
  for (texts, preview) in [
    (vec![], None),
    (vec![""], None),
    (vec!["", ""], Some("")),
    (vec!["\t\u{2003}"], Some("")),
  ] {
    let content: Vec<_> = texts
      .iter()
      .map(|text| json!({"type": "text", "text": text}))
      .collect();
    let last = assistant("stop", json!({"content": content}));
    assert_eq!(answer_preview(&last).as_deref(), preview);
    assert_eq!(full_answer(&last), None);
  }
}

#[test]
fn answers_separate_only_text_blocks_including_empty_ones() {
  let last = assistant(
    "stop",
    json!({"content": [
      {"type": "text", "text": "a "},
      {"type": "thinking", "thinking": "hidden"},
      {"type": "text", "text": ""},
      {"type": "text", "text": "\tb"}
    ]}),
  );
  assert_eq!(answer_preview(&last).as_deref(), Some("a b"));
  assert_eq!(full_answer(&last).as_deref(), Some("a \n\n\n\n\tb"));
}

#[test]
fn an_answer_can_start_beyond_the_cap_mid_separator() {
  let spaces = " ".repeat(RLM_CHILD_ANSWER_MAX_BYTES - 1);
  let last = assistant(
    "stop",
    json!({"content": [
      {"type": "text", "text": spaces},
      {"type": "text", "text": "answer"}
    ]}),
  );
  assert_eq!(answer_preview(&last).as_deref(), Some("answer"));
  assert_eq!(full_answer(&last), Some(spaces + "\n"));
}

#[test]
fn a_split_code_point_ends_the_answer_even_with_more_blocks() {
  let prefix = "a".repeat(RLM_CHILD_ANSWER_MAX_BYTES - 3);
  let last = assistant(
    "stop",
    json!({"content": [
      {"type": "text", "text": prefix},
      {"type": "text", "text": "é"},
      {"type": "text", "text": "z"}
    ]}),
  );
  assert_eq!(full_answer(&last), Some(prefix + "\n\n"));
}

/// Regression (stuck.md cause 3): a child that ended its turn while a
/// background job it started still runs is idle with that job, not
/// answered.
#[test]
fn an_answer_with_a_pending_job_is_idle() {
  let last = assistant("stop", json!({}));
  assert_eq!(
    run_outcome(false, 1, Some(&last)),
    RlmChildRunState::Idle { pending_jobs: 1 }
  );
  assert_eq!(
    run_outcome(false, 0, Some(&last)),
    RlmChildRunState::Answered {
      answer_preview: Some("The full check is running.".to_owned()),
    }
  );
  assert_eq!(run_outcome(true, 1, Some(&last)), RlmChildRunState::Running);
}

/// Regression (stuck.md causes 3 and 6): a run that ended on a
/// provider error is a failure with the provider's classified kind,
/// even while a background job remains.
#[test]
fn a_provider_error_is_a_typed_failure() {
  let mut details = JsonObject::new();
  details.insert("kind".to_owned(), json!("auth"));
  details.insert("status".to_owned(), json!(401));
  let mut last = assistant(
    "error",
    json!({ "errorMessage": "401 OAuth access token has expired" }),
  );
  last.diagnostics = Some(vec![AssistantMessageDiagnostic {
    kind: DiagnosticKind::parse(PROVIDER_STREAM_FAILURE),
    error: None,
    details: Some(details),
  }]);
  assert_eq!(
    run_outcome(false, 1, Some(&last)),
    RlmChildRunState::Failed {
      failure: ChildFailure::Provider {
        kind: StreamFailureKind::Auth,
      },
      error: "401 OAuth access token has expired".to_owned(),
    }
  );
  // An error without a classified diagnostic still fails, as unknown.
  let unclassified = assistant(
    "error",
    json!({ "errorMessage": "No API key for provider: anthropic" }),
  );
  assert_eq!(
    run_outcome(false, 0, Some(&unclassified)),
    RlmChildRunState::Failed {
      failure: ChildFailure::Provider {
        kind: StreamFailureKind::Unknown,
      },
      error: "No API key for provider: anthropic".to_owned(),
    }
  );
}

#[test]
fn an_aborted_run_is_an_aborted_failure() {
  let last = assistant("aborted", json!({}));
  assert_eq!(
    run_outcome(false, 0, Some(&last)),
    RlmChildRunState::Failed {
      failure: ChildFailure::Aborted,
      error: "The child's run failed (aborted)".to_owned(),
    }
  );
}

/// The core showing a conversation with `entries`, as a new snapshot
/// installs it (the ledger reads a replaced view again).
fn show(core: &mut SessionCore, entries: &[serde_json::Value]) {
  let snapshot = serde_json::from_value(json!({
      "entries": entries, "tools": [], "nestedTools": [], "compactions": [], "inbox": [],
      "agent": {}, "usage": { "models": {}, "tools": {} },
  }))
  .expect("snapshot");
  core.view = Some(crate::worker::durable_host::ShownView {
    epoch: 1,
    translator: crate::worker::durable_host::translator::EventTranslator::new(
      &snapshot,
      crate::worker::durable_host::translator::CoalesceMode::Immediate,
    ),
    inbox: Vec::new(),
    active: None,
    unknown_effects: Vec::new(),
    ran_effects: Vec::new(),
    loop_status: None,
    acceptance: serde_json::Value::Null,
    workers: Vec::new(),
    paused: false,
  });
}

/// One round: the call `read {"path": path}` with id `id`, its result
/// `text`, and some words around the call.
fn round(entries: &mut Vec<serde_json::Value>, id: &str, path: &str, text: &str) {
  let mut call = serde_json::to_value(assistant("toolUse", json!({}))).expect("json");
  call["content"] = json!([
      { "type": "thinking", "thinking": format!("thinking about {id}") },
      { "type": "text", "text": format!("Let me check again ({id}).") },
      { "type": "toolCall", "id": id, "name": "read", "arguments": { "path": path } },
  ]);
  let result = json!({
      "role": "toolResult", "toolCallId": id, "toolName": "read",
      "content": [{ "type": "text", "text": text }], "isError": false, "timestamp": 2,
  });
  for (kind, message) in [("pi.assistant", call), ("pi.toolResult", result)] {
    let id = entries.len() + 1;
    entries.push(json!({ "model": [message], "kind": kind, "id": id, "conversationId": 1 }));
  }
}

/// Regression (audit H7): the progress token was the session's event
/// sequence, so a child that loops (the same call with the same result,
/// new words and thinking each time, streamed events) moved it at every
/// poll and was never stalled. The token is the session's work now:
/// a repeat keeps it, a new result or a new progress note moves it.
#[test]
fn a_looping_child_keeps_its_progress_token() {
  let mut core = SessionCore::test_core("/tmp".to_owned());
  let mut entries = Vec::new();
  let mut tokens = Vec::new();
  round(&mut entries, "c1", "a.rs", "fn a() {}");
  show(&mut core, &entries);
  tokens.push(work_progress(&mut core));
  for id in ["c2", "c3", "c4"] {
    core.last_event_sequence += 50;
    round(&mut entries, id, "a.rs", "fn a() {}");
    show(&mut core, &entries);
    tokens.push(work_progress(&mut core));
  }
  round(&mut entries, "c5", "a.rs", "fn a() { b() }");
  show(&mut core, &entries);
  tokens.push(work_progress(&mut core));
  core.progress_note = Some(crate::worker::summary::TimedNote {
    text: "editing a.rs".to_owned(),
    at_ms: 1,
  });
  tokens.push(work_progress(&mut core));
  tokens.push(work_progress(&mut core));
  assert_eq!(tokens, vec![1, 1, 1, 1, 2, 3, 3]);
}
