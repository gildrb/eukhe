use super::*;
use eukhe_durable::harness::{AgentEvent, SnapshotEvent};
use eukhe_durable::types::{EntryId, EntryRecord};
use eukhe_types::pi_ai::Model;

pub(super) fn entry(
  id: u64,
  kind: &str,
  model: Option<Value>,
  data: Option<Value>,
) -> Arc<EntryRecord> {
  let mut value = json!({ "id": id, "conversationId": 1, "kind": kind });
  if let Some(model) = model {
    value["model"] = json!([model]);
  }
  if let Some(data) = data {
    value["data"] = data;
  }
  Arc::new(serde_json::from_value(value).expect("entry"))
}

fn user(text: &str, timestamp: u64) -> Value {
  json!({ "role": "user", "content": text, "timestamp": timestamp })
}

pub(super) fn assistant(text: &str, stop: &str, timestamp: u64) -> Value {
  json!({
    "role": "assistant", "api": "faux", "provider": "faux", "model": "m",
    "content": [{ "type": "text", "text": text }], "stopReason": stop,
    "timestamp": timestamp,
    "usage": { "input": 100, "output": 0, "cacheRead": 0, "cacheWrite": 0,
      "totalTokens": 100,
      "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 } },
  })
}

fn tool(text: &str, timestamp: u64) -> Value {
  json!({ "role": "toolResult", "toolCallId": "c", "toolName": "read",
    "content": [{ "type": "text", "text": text }], "isError": false, "timestamp": timestamp })
}

fn snapshot(entries: Vec<Arc<EntryRecord>>) -> SnapshotEvent {
  let mut snapshot: SnapshotEvent = serde_json::from_value(json!({
    "entries": [], "tools": [], "nestedTools": [], "compactions": [], "inbox": [],
    "agent": {}, "usage": { "models": {}, "tools": {} },
  }))
  .expect("snapshot");
  snapshot.entries = entries;
  snapshot
}

fn replace(core: &mut SessionCore, entries: Vec<Arc<EntryRecord>>) {
  core
    .view
    .as_mut()
    .expect("view")
    .translator
    .translate(&AgentEvent::Snapshot(snapshot(entries)));
}

fn model() -> Model {
  use eukhe_ai::providers::faux::{faux_provider, RegisterFauxProviderOptions};
  let mut model = faux_provider(RegisterFauxProviderOptions::default()).get_model();
  model.context_window = 10_000;
  model
}

// The unchanged live-field construction is shared; every historical field
// below independently follows the previous wire-materializing implementation.
fn reference_summary(core: &SessionCore, model: Option<&Model>) -> SessionSummary {
  let mut summary = summary_snapshot(core, model, false, None).summary;
  let view = core.view.as_ref();
  let mirror = view.map(|view| view.translator.mirror());
  summary.message_count = message_count(core);
  summary.lifecycle = active_lifecycle(
    core.runtime_kind,
    summary.message_count == 0,
    core.is_busy(),
  )
  .to_owned();
  summary.last_activity_at = view
    .and_then(last_timestamp_ms)
    .map(crate::util::iso_from_unix_ms)
    .or_else(|| core.created_at.clone());
  summary.modified.clone_from(&summary.last_activity_at);
  summary.first_message = mirror.and_then(|mirror| {
    mirror
      .entries
      .iter()
      .filter(|entry| entry.kind == USER_ENTRY.kind())
      .map(AsRef::as_ref)
      .filter_map(entry_wire_message)
      .find(|message| message_role(message) == Some(MessageRole::User))
      .map(|message| crate::types::message_text(&message))
  });
  summary.note = mirror.and_then(|mirror| {
    reference_roster_note(
      &note_candidates(
        mirror
          .entries
          .iter()
          .map(AsRef::as_ref)
          .filter_map(entry_wire_message),
      ),
      core.progress_note.as_ref(),
    )
  });
  summary.context_usage = mirror
    .zip(model.and_then(crate::state_getters::ContextMeter::of_model))
    .map(|(mirror, meter)| {
      crate::state_getters::context_usage(
        &eukhe_durable::harness::derive_view(&mirror.entries),
        &meter,
      )
    });
  summary
}

fn assert_equivalent(core: &SessionCore, model: &Model) -> SessionSummary {
  let actual = session_summary(core, Some(model), false, None);
  let expected = reference_summary(core, Some(model));
  assert_eq!(
    serde_json::to_value(&actual).expect("actual"),
    serde_json::to_value(expected).expect("reference")
  );
  actual
}

#[test]
fn complete_summary_matches_wire_history_with_large_hidden_custom_and_malformed_rows() {
  let payload = "tool payload λ\n".repeat(4096);
  let mut entries = vec![
    entry(
      1,
      "pi.user",
      Some(user("hidden continuation", 1)),
      Some(json!({ "origin": { "kind": "director" } })),
    ),
    entry(
      2,
      "eukhe.custom",
      None,
      Some(json!({ "customType": "agent_message", "display": false,
      "details": { "message": "kickoff task" }, "content": payload })),
    ),
    entry(
      3,
      "pi.user",
      Some(json!({ "role": "user", "timestamp": 3, "content": [
      { "type": "image", "data": payload, "mimeType": "image/png" },
      { "type": "text", "text": "first" }, { "type": "text", "text": "user" },
    ] })),
      None,
    ),
    entry(
      4,
      "pi.assistant",
      Some(assistant("old report", "stop", 4)),
      None,
    ),
  ];
  for id in 5..105 {
    entries.push(entry(id, "pi.tool-result", Some(tool(&payload, id)), None));
  }
  entries.extend([
    entry(
      105,
      "eukhe.custom",
      None,
      Some(json!({ "customType": "broken", "display": false,
      "content": [{ "type": "image", "data": 7, "mimeType": "image/png" }] })),
    ),
    entry(
      106,
      "pi.assistant",
      Some(assistant("new report\nsecond line", "pending", 106)),
      None,
    ),
    entry(
      107,
      "pi.assistant",
      Some(user("wrong model role", 107)),
      None,
    ),
    entry(108, "pi.compaction", None, Some(json!({ "reason": false }))),
    entry(
      109,
      "eukhe.custom-state",
      None,
      Some(json!({ "payload": payload })),
    ),
    entry(
      110,
      "eukhe.compaction-summary",
      None,
      Some(json!({ "summary": payload, "timestamp": 0 })),
    ),
  ]);
  let mut core = tests::core_with(vec![], vec![], vec![]);
  replace(&mut core, entries);
  let model = model();
  let actual = assert_equivalent(&core, &model);
  assert_eq!(actual.first_message.as_deref(), Some("first user"));
  assert_eq!(actual.note.as_deref(), Some("new report"));
  core.progress_note = Some(TimedNote {
    text: "fresh progress".to_owned(),
    at_ms: 106,
  });
  assert_eq!(
    assert_equivalent(&core, &model).note.as_deref(),
    Some("fresh progress")
  );
}

#[test]
fn summary_snapshot_survives_same_length_replacement_edits_and_compaction() {
  let entries = vec![
    entry(1, "pi.user", Some(user("original task", 1)), None),
    entry(
      2,
      "pi.assistant",
      Some(assistant("original report", "stop", 2)),
      None,
    ),
    entry(
      3,
      "pi.user",
      Some(user(&"tail context ".repeat(512), 3)),
      None,
    ),
    entry(4, "eukhe.custom-state", None, Some(json!({}))),
  ];
  let mut core = tests::core_with(vec![], vec![], vec![]);
  replace(&mut core, entries.clone());
  let model = model();
  let captured = summary_snapshot(&core, Some(&model), false, None);
  let expected_capture = reference_summary(&core, Some(&model));
  let original = assert_equivalent(&core, &model);
  let mut replaced = entries;
  replaced[0] = entry(1, "pi.user", Some(user("replacement task", 11)), None);
  replaced[1] = entry(
    2,
    "pi.assistant",
    Some(assistant("replacement report", "stop", 12)),
    None,
  );
  replace(&mut core, replaced.clone());
  let replacement = assert_equivalent(&core, &model);
  assert_ne!(replacement.first_message, original.first_message);
  assert_ne!(replacement.note, original.note);
  assert_eq!(
    serde_json::to_value(captured.finish()).expect("capture"),
    serde_json::to_value(expected_capture).expect("reference")
  );

  let mut edited = replaced.clone();
  Arc::make_mut(&mut edited[3]).edits = Some(vec![serde_json::from_value(json!({
    "target": 3, "action": "omit",
  }))
  .expect("edit")]);
  replace(&mut core, edited);
  let after_edit = assert_equivalent(&core, &model);
  assert_ne!(after_edit.context_usage, replacement.context_usage);

  let mut compacted = replaced;
  compacted[3] = entry(
    4,
    "pi.compaction",
    Some(user("compact summary", 14)),
    Some(json!({ "reason": "manual" })),
  );
  Arc::make_mut(&mut compacted[3]).head = Some(EntryId::from_number(4));
  replace(&mut core, compacted);
  let after_compaction = assert_equivalent(&core, &model);
  assert_ne!(after_compaction.context_usage, replacement.context_usage);
  assert_eq!(
    after_compaction.message_count,
    replacement.message_count + 1
  );
}

#[test]
fn appended_context_edits_and_message_ends_invalidate_shared_history() {
  let mut core = tests::core_with(vec![], vec![], vec![]);
  replace(
    &mut core,
    vec![entry(
      1,
      "pi.user",
      Some(user(&"context ".repeat(256), 1)),
      None,
    )],
  );
  let model = model();
  let original = assert_equivalent(&core, &model);
  let mut edit = entry(2, "eukhe.custom-state", None, None);
  Arc::make_mut(&mut edit).edits = Some(vec![serde_json::from_value(json!({
    "target": 1, "action": "replace", "messages": [user("short", 1)],
  }))
  .expect("edit")]);
  core
    .view
    .as_mut()
    .expect("view")
    .translator
    .translate(&AgentEvent::EntryAppended { entry: edit });
  let edited = assert_equivalent(&core, &model);
  assert_eq!(edited.message_count, original.message_count);
  assert_ne!(edited.context_usage, original.context_usage);
  let report = entry(
    3,
    "pi.assistant",
    Some(assistant("finished", "stop", 3)),
    None,
  );
  core
    .view
    .as_mut()
    .expect("view")
    .translator
    .translate(&AgentEvent::MessageEnd { entry: report });
  assert_eq!(
    assert_equivalent(&core, &model).note.as_deref(),
    Some("finished")
  );
}

#[test]
fn capture_defers_history_work_and_keeps_the_captured_history_after_replacement() {
  let core = Mutex::new(tests::core_with(vec![], vec![], vec![]));
  let model = model();
  let captured = {
    let mut core = lock_core(&core);
    replace(
      &mut core,
      vec![entry(1, "pi.user", Some(user("captured", 10)), None)],
    );
    summary_snapshot(&core, Some(&model), false, None)
  };
  let history = captured.history.as_ref().expect("history");
  assert!(
    history.derived.get().is_none(),
    "capture must not project payloads under core"
  );
  assert!(
    history.context.get().is_none(),
    "capture must not derive context under core"
  );
  let summary = captured.finish();
  let mut core = lock_core(&core);
  replace(
    &mut core,
    vec![entry(1, "pi.user", Some(user("newer", 20)), None)],
  );
  assert_eq!(summary.first_message.as_deref(), Some("captured"));
  assert_eq!(
    summary.last_activity_at,
    Some(crate::util::iso_from_unix_ms(10))
  );
  assert_eq!(
    assert_equivalent(&core, &model).first_message.as_deref(),
    Some("newer")
  );
}

#[test]
fn cached_context_uses_the_current_model_meter() {
  let mut core = tests::core_with(vec![], vec![], vec![]);
  replace(
    &mut core,
    vec![entry(1, "pi.user", Some(user("context to count", 1)), None)],
  );
  let mut model = model();
  let before = assert_equivalent(&core, &model)
    .context_usage
    .expect("usage");
  model.context_window *= 2;
  let after = assert_equivalent(&core, &model)
    .context_usage
    .expect("usage");
  assert_eq!(after["tokens"], before["tokens"]);
  assert_eq!(after["contextWindow"], json!(model.context_window));
  assert_ne!(after["percent"], before["percent"]);
}

#[test]
fn count_only_reads_do_not_materialize_narrative_or_context_payloads() {
  let history = SummaryHistory::new(vec![
    entry(
      1,
      "pi.user",
      Some(user(&"large user text ".repeat(8192), 1)),
      None,
    ),
    entry(
      2,
      "pi.assistant",
      Some(assistant(&"large report ".repeat(8192), "stop", 2)),
      None,
    ),
    entry(
      3,
      "pi.tool-result",
      Some(tool(&"large tool output ".repeat(8192), 3)),
      None,
    ),
  ]);
  let counts = history.message_counts();
  assert_eq!(
    (
      counts.total_messages,
      counts.user_messages,
      counts.assistant_messages,
      counts.tool_results
    ),
    (3, 1, 1, 1)
  );
  assert!(
    history.derived.get().is_none(),
    "counting must not copy user/report text"
  );
  assert!(
    history.context.get().is_none(),
    "counting must not derive model context"
  );
}

/// Opt-in ~1s source-mechanism probe. Times are observations, never pass gates.
/// JSON bytes are wire payload materialization, not allocator-event counts.
#[test]
#[ignore = "manual scoped counting/materialization/core-lock probe"]
fn summary_count_materialization_probe() {
  use std::hint::black_box;
  use std::time::{Duration, Instant};
  let payload = "x".repeat(16 * 1024);
  let mut entries = vec![entry(1, "pi.user", Some(user("task", 1)), None)];
  for id in 2..102 {
    entries.push(entry(id, "pi.tool-result", Some(tool(&payload, id)), None));
  }
  let core = Mutex::new(tests::core_with(vec![], vec![], vec![]));
  replace(&mut lock_core(&core), entries.clone());
  let wire_bytes: usize = entries
    .iter()
    .filter_map(|entry| entry_wire_message(entry))
    .map(|message| serde_json::to_vec(&message).expect("wire").len())
    .sum();
  let started = Instant::now();
  for _ in 0..64 {
    assert_eq!(black_box(message_count(&lock_core(&core))), 101);
  }
  let baseline_count = started.elapsed();
  let started = Instant::now();
  for _ in 0..64 {
    assert_eq!(
      black_box(
        entries
          .iter()
          .filter(|entry| entry_has_wire_message(entry))
          .count()
      ),
      101
    );
  }
  let projected_count = started.elapsed();
  let (mut baseline_lock, mut cold_capture_lock, mut warm_capture_lock) =
    (Duration::ZERO, Duration::ZERO, Duration::ZERO);
  for _ in 0..32 {
    replace(&mut lock_core(&core), entries.clone());
    let captured = {
      let core = lock_core(&core);
      let started = Instant::now();
      let snapshot = summary_snapshot(&core, None, false, None);
      cold_capture_lock += started.elapsed();
      snapshot
    }
    .finish();
    let warm = {
      let core = lock_core(&core);
      let started = Instant::now();
      let snapshot = summary_snapshot(&core, None, false, None);
      warm_capture_lock += started.elapsed();
      snapshot
    }
    .finish();
    let expected = {
      let core = lock_core(&core);
      let started = Instant::now();
      let summary = reference_summary(&core, None);
      baseline_lock += started.elapsed();
      summary
    };
    let expected = serde_json::to_value(expected).expect("reference");
    assert_eq!(serde_json::to_value(captured).expect("captured"), expected);
    assert_eq!(serde_json::to_value(warm).expect("warm"), expected);
  }
  eprintln!("summary probe: entries=101 tool_payload_bytes=16384 count_repeats=64 baseline_count={baseline_count:?} projected_count={projected_count:?} snapshot_repeats=32 baseline_core_held={baseline_lock:?} cold_capture_core_held={cold_capture_lock:?} warm_capture_core_held={warm_capture_lock:?} baseline_wire_json_bytes_per_count={wire_bytes} projected_full_message_json_bytes_per_count=0");
}
