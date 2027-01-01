use eukhe_chord::json::to_json;
use eukhe_durable::types::{
  ConversationSemantics, DocumentId, DocumentRecord, DocumentRecordScope, Seq,
};
use serde_json::json;

use super::*;

const CONVERSATION: ConversationId = ConversationId::from_number(1);

fn assistant_entry(id: u64, message: AssistantMessage) -> CommitChange {
  CommitChange::Entry(Arc::new(EntryRecord {
    model: Some(vec![Message::Assistant(message)]),
    data: None,
    edits: None,
    kind: ASSISTANT_ENTRY.kind().to_owned(),
    id: EntryId::from_number(id),
    conversation_id: CONVERSATION,
    head: None,
    by_task_id: None,
  }))
}

/// The conversation's `pi.live` revision `value`, or its retirement.
fn live(value: Option<serde_json::Value>) -> CommitChange {
  let value = value.map(|value| {
    let JsonValue::Object(object) = to_json(&value).unwrap() else {
      panic!("pi.live is an object");
    };
    object
  });
  CommitChange::Document(DocumentCommitChange::Document {
    record: DocumentRecord {
      id: DocumentId::from_number(3),
      kind: LIVE_DOC.definition().kind.to_owned(),
      key: None,
      scope: DocumentRecordScope::Conversation {
        conversation_id: CONVERSATION,
        semantics: ConversationSemantics::Latest(LatestFork::Initial),
      },
      created_at: Seq::from_number(1),
      retired_at: None,
    },
    conversation_id: Some(CONVERSATION),
    version: value.is_some().then_some(1),
    value,
    ops: Arc::from(Vec::new()),
  })
}

/// The live state of run task 5 with a retry scheduled.
fn retry_scheduled() -> serde_json::Value {
  json!({
      "run": { "taskId": 5, "inputs": [] },
      "generation": { "attempt": 1, "retry": { "at": 1000, "error": "429" } },
  })
}

fn publication(seq: u64, changes: Vec<CommitChange>) -> CommitPublication {
  CommitPublication {
    seq: Seq::from_number(seq),
    changes,
  }
}

/// A failed attempt committed with its retry opens an episode; the
/// answer of the same run ends it as recovered.
#[test]
fn an_answer_after_a_scheduled_retry_ends_the_episode() {
  let mut episodes = Episodes::default();
  let failed = publication(
    1,
    vec![
      assistant_entry(4, failure("429", true)),
      live(Some(retry_scheduled())),
    ],
  );
  assert_eq!(episodes.observe(&failed).unwrap(), []);
  assert_eq!(
    episodes.retrying,
    HashMap::from([(CONVERSATION, TaskId::from_number(5))])
  );
  let answer = message("stop", None, false);
  let answered = publication(
    2,
    vec![assistant_entry(6, answer.clone()), live(Some(json!({})))],
  );
  assert_eq!(
    episodes.observe(&answered).unwrap(),
    [Observed::Ended {
      conversation_id: CONVERSATION,
      entry_id: EntryId::from_number(6),
      message: Box::new(answer),
    }]
  );
  assert_eq!(episodes.retrying, HashMap::new());
}

#[test]
fn an_exhausted_retry_reports_the_ending_rate_limit() {
  use crate::session::admission::{AdmissionFeedback, AdmissionOutcome};
  use eukhe_types::pi_ai::{AssistantMessageDiagnostic, DiagnosticKind};

  let mut episodes = Episodes::default();
  let failed = publication(
    1,
    vec![
      assistant_entry(4, failure("503", true)),
      live(Some(retry_scheduled())),
    ],
  );
  assert_eq!(episodes.observe(&failed).unwrap(), []);
  let mut limited = failure("429 rate limit", false);
  limited.diagnostics = Some(vec![AssistantMessageDiagnostic {
    kind: DiagnosticKind::ProviderStreamFailure,
    error: None,
    details: json!({"status": 429, "retryAfterMs": 7_000})
      .as_object()
      .cloned(),
  }]);
  let exhausted = publication(2, vec![assistant_entry(6, limited), live(Some(json!({})))]);
  let ended = episodes.observe(&exhausted).unwrap();
  let [Observed::Ended { message, .. }] = ended.as_slice() else {
    panic!("expected one ending: {ended:?}");
  };
  assert_eq!(
    AdmissionFeedback::of(message),
    AdmissionFeedback {
      outcome: AdmissionOutcome::RateLimited,
      retry_after_ms: Some(7_000),
    }
  );
}

/// Regression: a `pi.live` revision that does not decode is an error,
/// never "no retry scheduled" (which ended the episode at its first
/// failed attempt).
#[test]
fn an_undecodable_live_revision_is_an_error() {
  let mut episodes = Episodes::default();
  let commit = publication(
    1,
    vec![
      assistant_entry(4, failure("429", true)),
      live(Some(json!({
          "run": { "taskId": 5, "inputs": [] },
          "generation": [{ "retry": { "at": 1000, "error": "429" } }],
      }))),
    ],
  );
  assert!(episodes.observe(&commit).is_err());
}

/// Regression: an episode whose run ends without an assistant entry
/// (an abort during the backoff) is no longer tracked, so the next
/// run's first-try answer reports nothing.
#[test]
fn a_run_ending_during_the_backoff_ends_its_episode() {
  let mut episodes = Episodes::default();
  let failed = publication(
    1,
    vec![
      assistant_entry(4, failure("429", true)),
      live(Some(retry_scheduled())),
    ],
  );
  assert_eq!(episodes.observe(&failed).unwrap(), []);
  let aborted = publication(2, vec![live(Some(json!({})))]);
  assert_eq!(episodes.observe(&aborted).unwrap(), []);
  assert_eq!(episodes.retrying, HashMap::new());
  let next_run = publication(
    3,
    vec![
      assistant_entry(6, message("stop", None, false)),
      live(Some(json!({ "run": { "taskId": 9, "inputs": [] } }))),
    ],
  );
  assert_eq!(episodes.observe(&next_run).unwrap(), []);
}

/// A run replaced by another one, or a retired `pi.live`, ends the
/// episode too.
#[test]
fn a_replaced_run_or_retired_live_ends_the_episode() {
  for ending in [
    live(Some(json!({ "run": { "taskId": 9, "inputs": [] } }))),
    live(None),
  ] {
    let mut episodes = Episodes::default();
    let failed = publication(
      1,
      vec![
        assistant_entry(4, failure("429", true)),
        live(Some(retry_scheduled())),
      ],
    );
    assert_eq!(episodes.observe(&failed).unwrap(), []);
    assert_eq!(episodes.observe(&publication(2, vec![ending])).unwrap(), []);
    assert_eq!(episodes.retrying, HashMap::new());
  }
}

fn message(stop_reason: &str, error: Option<&str>, provider_failure: bool) -> AssistantMessage {
  let mut value = serde_json::json!({
      "role": "assistant", "content": [], "api": "openai-completions",
      "provider": "local", "model": "m", "stopReason": stop_reason, "timestamp": 0,
      "usage": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0,
                 "totalTokens": 0,
                 "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0,
                           "total": 0 } },
  });
  if let Some(error) = error {
    value["errorMessage"] = serde_json::Value::from(error);
  }
  if provider_failure {
    value["diagnostics"] = serde_json::json!([{
        "type": "provider_stream_failure", "timestamp": 0,
        "details": { "kind": "payment_required" },
    }]);
  }
  serde_json::from_value(value).expect("assistant message")
}

fn failure(error: &str, provider_failure: bool) -> AssistantMessage {
  message("error", Some(error), provider_failure)
}

/// The episode verdicts: a recovered answer names the newest failed
/// attempt's error, an exhausted one the final error, and a
/// first-attempt failure discloses only when it is a provider failure.
#[test]
fn rows_follow_the_episode_shape() {
  let outcome_row = |ending: &AssistantMessage, failed: &[AssistantMessage]| {
    failed
      .iter()
      .fold(RetryHistory::new(ending), RetryHistory::with_attempt)
      .finish()
  };
  let answer = message("stop", None, false);
  let recovered = outcome_row(&answer, &[failure("second", true), failure("first", true)])
    .expect("recovered row");
  assert!(recovered.success);
  assert_eq!(
    (recovered.attempts, recovered.error.as_str()),
    (2, "second")
  );
  assert!(outcome_row(&answer, &[]).is_none());

  let exhausted = outcome_row(&failure("final", true), &[failure("earlier", true)]).expect("row");
  assert!(!exhausted.success);
  assert_eq!((exhausted.attempts, exhausted.error.as_str()), (1, "final"));

  let permanent = outcome_row(&failure("402 drained", true), &[]).expect("row");
  assert_eq!((permanent.attempts, permanent.success), (0, false));
  assert!(outcome_row(&failure("lifecycle", false), &[]).is_none());
}
