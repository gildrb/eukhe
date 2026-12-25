use super::{step, HashSet, HeadlessPrimary, MessageContent, Primary, Step, Walk};
use eukhe_durable::types::EntryRecord;

/// The `provider_retry_outcome` row of an episode (the durable shape
/// the retry observer appends after the answer that ended it).
fn retry_outcome_row(success: bool) -> EntryRecord {
  serde_json::from_value(serde_json::json!({
      "kind": "eukhe.custom", "id": 17, "conversationId": 1,
      "data": {
          "customType": "provider_retry_outcome",
          "content": "Recovered after 1 retries: 500 stub: internal server error",
          "display": true,
          "details": { "success": success, "attempts": 1, "finalError": "500" },
      },
  }))
  .expect("an entry record")
}

/// A recovered episode's row trails the answer that settled it: the
/// walk passes over it to that answer (TS print mode prints the last
/// assistant message).
#[test]
fn a_recovered_retry_row_does_not_hide_the_answer() {
  assert!(matches!(
    step(retry_outcome_row(true), &HashSet::new()),
    Step::Skip
  ));
}

/// A failed episode's row still ends the walk: the run has no answer.
#[test]
fn a_failed_retry_row_ends_the_walk() {
  assert!(matches!(
    step(retry_outcome_row(false), &HashSet::new()),
    Step::Stop(None)
  ));
}

/// A budget notice is never the answer (the wrap-up's display row
/// trails the final answer whose request carried it; a set or low row
/// is last when its request never answered): the walk passes over them.
#[test]
fn a_budget_notice_does_not_hide_the_answer() {
  let entries: Vec<EntryRecord> = serde_json::from_value(serde_json::json!([
      { "kind": "eukhe.custom", "id": 4, "conversationId": 1,
        "data": { "customType": "eukhe.budget", "display": true,
          "content": "[budget] The tokens budget of this task is used up for work." } },
      { "kind": "eukhe.custom", "id": 3, "conversationId": 1,
        "model": [{ "role": "user",
          "content": [{ "type": "text", "text": "[budget] This task has a budget: 3 requests." }],
          "timestamp": 3 }],
        "data": { "customType": "eukhe.budget.status", "display": true } },
      { "kind": "pi.assistant", "id": 2, "conversationId": 1,
        "model": [{ "role": "assistant",
          "content": [{ "type": "text", "text": "ok" }],
          "api": "faux", "provider": "faux", "model": "faux-1",
          "usage": { "input": 0, "output": 1, "cacheRead": 0, "cacheWrite": 0,
            "totalTokens": 1,
            "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 } },
          "stopReason": "stop", "timestamp": 2 }] },
  ]))
  .expect("entry records");
  let mut walk = Walk::default();
  let ended: Vec<bool> = entries.into_iter().map(|entry| walk.take(entry)).collect();
  assert_eq!(ended, vec![false, false, true]);
  let primary = walk.result.primary.expect("the answer");
  let HeadlessPrimary::Answer(content) = &primary else {
    panic!("expected an answer, got {primary:?}");
  };
  assert_eq!(
    (primary.kind(), content.content_text("").as_ref()),
    (Primary::Answer, "ok")
  );
}

/// The warning row of a truncated answer trails the answer the run
/// kept: the walk takes its text and passes over it to that answer.
#[test]
fn a_truncated_answer_warning_does_not_hide_the_answer() {
  let text = "Response hit the faux/faux-1 output limit (8 tokens) and was truncated.";
  let row: EntryRecord = serde_json::from_value(serde_json::json!({
      "kind": "eukhe.custom", "id": 17, "conversationId": 1,
      "data": { "customType": "eukhe.output_limit", "content": text, "display": true },
  }))
  .expect("an entry record");
  assert!(matches!(step(row, &HashSet::new()), Step::Warning(warning) if warning == text));
}

/// A cut reply the stop walk dropped stays in the transcript, out of
/// the model's context (the `pi.drop` entry after it omits it): the
/// walk passes over it to the user's prompt, so the run has no result
/// to print.
#[test]
fn a_dropped_reply_is_no_result() {
  let entries: Vec<EntryRecord> = serde_json::from_value(serde_json::json!([
      { "kind": "pi.drop", "id": 3, "conversationId": 1,
        "edits": [{ "target": 2, "action": "omit" }] },
      { "kind": "pi.assistant", "id": 2, "conversationId": 1,
        "model": [{ "role": "assistant",
          "content": [{ "type": "text", "text": "Here is the whole plan: first" }],
          "api": "faux", "provider": "faux", "model": "faux-1",
          "usage": { "input": 0, "output": 8, "cacheRead": 0, "cacheWrite": 0,
            "totalTokens": 8,
            "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 } },
          "stopReason": "length", "timestamp": 2 }] },
      { "kind": "pi.user", "id": 1, "conversationId": 1,
        "model": [{ "role": "user", "content": "go", "timestamp": 1 }] },
  ]))
  .expect("entry records");
  let mut walk = Walk::default();
  let ended: Vec<bool> = entries.into_iter().map(|entry| walk.take(entry)).collect();
  assert_eq!(
    (ended, walk.result.primary, walk.result.warnings),
    (vec![false, false, true], None, Vec::<String>::new())
  );
}

/// A failed reply is a budget refusal for the exit rule when its error
/// carries the budget-refusal diagnostic, else a provider error.
#[test]
fn a_budget_refusal_is_its_own_terminal_entry() {
  let failed = |diagnostics: serde_json::Value| {
    let row: EntryRecord = serde_json::from_value(serde_json::json!({
        "kind": "pi.assistant", "id": 2, "conversationId": 1,
        "model": [{ "role": "assistant", "content": [],
            "api": "faux", "provider": "faux", "model": "faux-1",
            "usage": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0,
              "totalTokens": 0,
              "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 } },
            "stopReason": "error",
            "errorMessage": "Budget exhausted (requests): the request was not sent.",
            "diagnostics": diagnostics, "timestamp": 2 }],
    }))
    .expect("an entry record");
    match step(row, &HashSet::new()) {
      Step::Stop(Some(primary)) => primary.kind(),
      Step::Stop(None) | Step::Outcome(_) | Step::Warning(_) | Step::Skip => {
        panic!("an assistant entry is the primary")
      }
    }
  };
  assert_eq!(
    [
      failed(serde_json::json!([{ "type": "budget_refusal", "timestamp": 2 }])),
      failed(serde_json::json!([])),
    ],
    [Primary::BudgetRefused, Primary::ProviderError]
  );
}
