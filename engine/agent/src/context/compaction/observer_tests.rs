use eukhe_chord::json::{to_json, JsonValue};
use eukhe_durable::types::TaskId;
use serde_json::json;

use super::*;

/// A terminal `pi.compaction` record of task 7 with `input` that
/// completed with `result`.
fn completed(input: &serde_json::Value, result: &serde_json::Value) -> TaskRecord {
  TaskRecord {
    id: TaskId::from_number(7),
    conversation_id: ConversationId::from_number(1),
    kind: COMPACTION_TASK.definition().name().to_owned(),
    version: 1,
    input: to_json(input).unwrap(),
    owner: None,
    background: true,
    abort_requested: false,
    abort_reason: None,
    abandon_on_restart: false,
    state: TaskState::Terminal {
      outcome: TaskOutcome::Completed {
        result: to_json(result).unwrap(),
      },
    },
    memos: None,
    started_at: None,
    ended_at: None,
  }
}

/// The settle reads the typed task input and result: a placed summary
/// entry is summarized, an empty result skipped.
#[test]
fn settle_reads_the_typed_input_and_result() {
  let threshold = json!({ "reason": "threshold" });
  let summarized = Settled {
    conversation_id: ConversationId::from_number(1),
    task_id: "7".to_owned(),
    outcome: SettledOutcome::Summarized(CompactionReason::Threshold),
  };
  assert_eq!(
    settle_of(&completed(&threshold, &json!({ "entryId": 12 }))).unwrap(),
    Some(summarized)
  );
  let skipped = Settled {
    conversation_id: ConversationId::from_number(1),
    task_id: "7".to_owned(),
    outcome: SettledOutcome::Report(CompactionOutcomeReason::Threshold, Problem::Skipped),
  };
  assert_eq!(
    settle_of(&completed(&threshold, &json!({}))).unwrap(),
    Some(skipped)
  );
}

/// Regression: an input or result that does not decode as the
/// compaction task's is an error, never a silent `Skipped` (the old
/// field-name probe read a non-object result as "no summary") or a
/// manual compaction (an unknown reason).
#[test]
fn an_undecodable_settle_is_an_error_not_a_skip() {
  let threshold = json!({ "reason": "threshold" });
  assert!(settle_of(&completed(&threshold, &json!("placed"))).is_err());
  assert!(settle_of(&completed(&threshold, &json!({ "entryId": "twelve" }))).is_err());
  assert!(settle_of(&completed(&json!({ "reason": "sideways" }), &json!({}))).is_err());
  // A live record of the same task is no settle yet; nothing decodes.
  let live = TaskRecord {
    state: TaskState::Running {
      checkpoint: JsonValue::Null,
    },
    ..completed(&json!("not an input"), &json!({}))
  };
  assert_eq!(settle_of(&live).unwrap(), None);
}
