use super::*;
use eukhe_types::pi_ai::{
  Api, AssistantContentBlock, KnownApi, ProviderId, ThinkingContent, Usage, UsageCost,
};

/// Tests that touch the `EUKHE_REQUEST_TIMING` env serialize on this
/// lock: the process env is global across parallel test threads.
static REQUEST_TIMING_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// TS `finalMessage()`: the usage the summary must account.
fn final_message() -> AssistantMessage {
  let mut message = empty_partial();
  message.content = vec![AssistantContentBlock::Thinking(ThinkingContent {
    thinking: "hm".into(),
    thinking_signature: None,
    redacted: None,
  })];
  message.usage = Usage {
    input: 800_000,
    output: 12,
    cache_read: 790_000,
    cache_write: 0,
    cache_write_1h: None,
    reasoning: None,
    total_tokens: 800_012,
    cost: UsageCost::default(),
  };
  message
}

fn empty_partial() -> AssistantMessage {
  AssistantMessage {
    content: Vec::new(),
    api: Api::Known(KnownApi::OpenAICompletions),
    provider: ProviderId::parse("bench"),
    model: "bench/bench-model".into(),
    response_model: None,
    response_id: None,
    provider_thinking_level: None,
    thinking_level: None,
    diagnostics: None,
    usage: Usage::default(),
    stop_reason: StopReason::Stop,
    deferred: None,
    error_message: None,
    raw_stop_reason: None,
    end_turn: None,
    timestamp: 0,
    duration_ms: None,
    timing: None,
  }
}

/// The timing entries from the JSONL log (TS `timingEntries()` filters
/// the sink by component).
fn timing_entries(path: &Path) -> Vec<Value> {
  let content = std::fs::read_to_string(path).unwrap_or_default();
  content
    .lines()
    .filter_map(|line| serde_json::from_str::<Value>(line).ok())
    .filter(|entry| entry.get("component").and_then(Value::as_str) == Some(LOG_COMPONENT))
    .collect()
}

fn phases_of(entries: &[Value]) -> Vec<&str> {
  entries
    .iter()
    .map(|entry| {
      entry
        .get("phase")
        .and_then(Value::as_str)
        .unwrap_or_default()
    })
    .collect()
}

/// Assert a measured-milliseconds field is present and non-negative,
/// then remove it so the whole entry object can be compared.
fn strip_measured(entry: &Value, keys: &[&str]) -> Value {
  let mut stripped = entry.clone();
  for key in keys {
    let measured = stripped
      .get(*key)
      .cloned()
      .unwrap_or_else(|| panic!("field {key} present: {entry}"));
    let measured = measured
      .as_f64()
      .unwrap_or_else(|| panic!("field {key} numeric: {entry}"));
    assert!(measured >= 0.0, "field {key} = {measured}");
    stripped
      .as_object_mut()
      .unwrap()
      .remove(*key)
      .unwrap_or_else(|| panic!("field {key} removed twice"));
  }
  stripped
}

/// Drop the log's reserved per-entry keys the old tests did not pin
/// (`ts`, `pid`).
fn strip_reserved(entry: Value) -> Value {
  let mut entry = entry;
  let object = entry.as_object_mut().unwrap();
  object.remove("ts");
  object.remove("pid");
  entry
}

fn wiring_at(dir: &Path) -> Arc<RequestTimingWiring> {
  Arc::new(RequestTimingWiring::new(dir))
}

/// The full timeline through this seam: request-sent, first-byte (from
/// the start event), first-token, and the done summary — the entries,
/// their order, and their whole shapes (every measured delta present
/// and non-negative, the TS fake-timer pins replaced by shape pins).
#[test]
fn emits_the_full_timeline() {
  let dir = tempfile::tempdir().unwrap();
  let log_path = dir.path().join("logs/agent.jsonl");
  let wiring = wiring_at(dir.path());
  let mut timing = start(wiring, "bench/bench-model");
  timing.request_sent();
  timing.event(&AssistantMessageEvent::Start {
    partial: empty_partial().into(),
  });
  timing.event(&AssistantMessageEvent::TextDelta {
    content_index: 0,
    delta: "hm".to_string(),
    partial: empty_partial().into(),
  });
  timing.event(&AssistantMessageEvent::TextEnd {
    content_index: 0,
    content: "hm".to_string(),
    partial: empty_partial().into(),
  });
  timing.done(&final_message());

  let entries = timing_entries(&log_path);
  assert_eq!(
    phases_of(&entries).join(","),
    "request-sent,first-byte,first-token,stream-done",
    "entries: {entries:?}"
  );
  let seqs: Vec<&Value> = entries
    .iter()
    .filter_map(|entry| entry.get("requestSeq"))
    .collect();
  assert_eq!(seqs.len(), 4, "every entry carries requestSeq");
  assert!(
    seqs.iter().all(|seq| *seq == seqs[0]),
    "one request sequence: {seqs:?}"
  );
  assert_eq!(
    strip_reserved(strip_measured(&entries[0], &["phaseMs"])),
    json!({
        "level": "info",
        "component": LOG_COMPONENT,
        "msg": "request timing",
        "phase": "request-sent",
        "requestSeq": 1,
        "model": "bench/bench-model",
    })
  );
  assert_eq!(
    strip_reserved(strip_measured(&entries[1], &["phaseMs"])),
    json!({
        "level": "info",
        "component": LOG_COMPONENT,
        "msg": "request timing",
        "phase": "first-byte",
        "requestSeq": 1,
        "model": "bench/bench-model",
    })
  );
  assert_eq!(
    strip_reserved(strip_measured(&entries[2], &["phaseMs"])),
    json!({
        "level": "info",
        "component": LOG_COMPONENT,
        "msg": "request timing",
        "phase": "first-token",
        "requestSeq": 1,
        "model": "bench/bench-model",
    })
  );
  let mut summary = strip_measured(&entries[3], &["totalMs"]);
  let phases = summary.get("phases").cloned().unwrap();
  for key in [
    "promptBuiltToRequestSentMs",
    "requestSentToFirstByteMs",
    "firstByteToFirstTokenMs",
    "firstTokenToStreamDoneMs",
  ] {
    let phase_ms = phases
      .get(key)
      .and_then(Value::as_f64)
      .unwrap_or_else(|| panic!("phase {key} present: {phases}"));
    assert!(phase_ms >= 0.0, "phase {key} = {phase_ms}");
  }
  summary
    .as_object_mut()
    .expect("an object")
    .remove("phases")
    .expect("the phases strip");
  assert_eq!(
    strip_reserved(summary),
    json!({
        "level": "info",
        "component": LOG_COMPONENT,
        "msg": "request timing summary",
        "phase": "stream-done",
        "requestSeq": 1,
        "outcome": "done",
        "model": "bench/bench-model",
        "stopReason": "stop",
        "usage": {
            "input": 800_000,
            "output": 12,
            "cacheRead": 790_000,
            "cacheWrite": 0,
        },
    })
  );
}

/// A request never marked sent (the faux-provider shape):
/// the request-sent entry and its summary deltas are absent, and
/// first-byte measures from the clock's creation with the TS
/// `phaseFrom` fallback label.
#[test]
fn first_byte_falls_back_without_request_sent() {
  let dir = tempfile::tempdir().unwrap();
  let log_path = dir.path().join("logs/agent.jsonl");
  let wiring = wiring_at(dir.path());
  let mut timing = start(wiring, "bench/bench-model");
  timing.event(&AssistantMessageEvent::Start {
    partial: empty_partial().into(),
  });
  timing.event(&AssistantMessageEvent::ThinkingDelta {
    content_index: 0,
    delta: "hm".to_string(),
    partial: empty_partial().into(),
  });
  timing.done(&final_message());

  let entries = timing_entries(&log_path);
  assert_eq!(
    phases_of(&entries).join(","),
    "first-byte,first-token,stream-done",
    "entries: {entries:?}"
  );
  assert_eq!(
    strip_reserved(strip_measured(&entries[0], &["phaseMs"])),
    json!({
        "level": "info",
        "component": LOG_COMPONENT,
        "msg": "request timing",
        "phase": "first-byte",
        "phaseFrom": "prompt-built",
        "requestSeq": 1,
        "model": "bench/bench-model",
    })
  );
  let phases = entries[2].get("phases").cloned().unwrap();
  assert!(phases.get("promptBuiltToRequestSentMs").is_none());
  assert!(phases.get("requestSentToFirstByteMs").is_none());
  assert!(phases.get("firstByteToFirstTokenMs").is_some());
  assert!(phases.get("firstTokenToStreamDoneMs").is_some());
}

/// Only the first content event marks first-token (TS
/// `FIRST_TOKEN_EVENT_TYPES` covers the starts and the deltas, the
/// mark fires once).
#[test]
fn first_token_marks_only_the_first_content_event() {
  let dir = tempfile::tempdir().unwrap();
  let log_path = dir.path().join("logs/agent.jsonl");
  let wiring = wiring_at(dir.path());
  let mut timing = start(wiring, "bench/bench-model");
  timing.request_sent();
  timing.event(&AssistantMessageEvent::Start {
    partial: empty_partial().into(),
  });
  timing.event(&AssistantMessageEvent::TextStart {
    content_index: 0,
    partial: empty_partial().into(),
  });
  timing.event(&AssistantMessageEvent::TextDelta {
    content_index: 0,
    delta: "a".to_string(),
    partial: empty_partial().into(),
  });
  timing.event(&AssistantMessageEvent::ToolCallStart {
    content_index: 1,
    partial: empty_partial().into(),
  });
  timing.done(&final_message());

  let entries = timing_entries(&log_path);
  assert_eq!(
    phases_of(&entries).join(","),
    "request-sent,first-byte,first-token,stream-done",
    "entries: {entries:?}"
  );
}

/// TS "reports provider failures as failed instead of losing the
/// timeline": the terminal failure summary carries the stop reason,
/// error message, and usage from the error message.
#[test]
fn reports_terminal_error_events_as_failed() {
  let dir = tempfile::tempdir().unwrap();
  let log_path = dir.path().join("logs/agent.jsonl");
  let wiring = wiring_at(dir.path());
  let mut timing = start(wiring, "bench/bench-model");
  timing.request_sent();
  let mut error = empty_partial();
  error.stop_reason = StopReason::Error;
  error.error_message = Some("upstream 429".to_string());
  error.usage = Usage {
    input: 10,
    output: 0,
    cache_read: 0,
    cache_write: 0,
    cache_write_1h: None,
    reasoning: None,
    total_tokens: 10,
    cost: UsageCost::default(),
  };
  timing.failed(&error);

  let entries = timing_entries(&log_path);
  assert_eq!(
    phases_of(&entries).join(","),
    "request-sent,stream-done",
    "entries: {entries:?}"
  );
  let mut summary = strip_measured(&entries[1], &["totalMs"]);
  summary.as_object_mut().unwrap().remove("phases").unwrap();
  assert_eq!(
    strip_reserved(summary),
    json!({
        "level": "info",
        "component": LOG_COMPONENT,
        "msg": "request timing summary",
        "phase": "stream-done",
        "requestSeq": 1,
        "outcome": "failed",
        "model": "bench/bench-model",
        "stopReason": "error",
        "errorMessage": "upstream 429",
        "usage": {
            "input": 10,
            "output": 0,
            "cacheRead": 0,
            "cacheWrite": 0,
        },
    })
  );
}

/// An aborted terminal error reports as aborted, not failed (the old
/// engine's error-event arm).
#[test]
fn aborted_errors_report_as_aborted() {
  let dir = tempfile::tempdir().unwrap();
  let log_path = dir.path().join("logs/agent.jsonl");
  let wiring = wiring_at(dir.path());
  let mut timing = start(wiring, "bench/bench-model");
  let mut error = empty_partial();
  error.stop_reason = StopReason::Aborted;
  timing.failed(&error);

  let entries = timing_entries(&log_path);
  assert_eq!(phases_of(&entries).join(","), "stream-done");
  assert_eq!(entries[0].get("outcome"), Some(&json!("aborted")));
  assert_eq!(entries[0].get("stopReason"), Some(&json!("aborted")));
}

/// The summary is emitted once: a done followed by a failed (or a
/// second done) reports one stream-done entry, exactly like the old
/// engine's `emitSummary` guard.
#[test]
fn the_summary_is_emitted_once() {
  let dir = tempfile::tempdir().unwrap();
  let log_path = dir.path().join("logs/agent.jsonl");
  let wiring = wiring_at(dir.path());
  let mut timing = start(wiring, "bench/bench-model");
  timing.done(&final_message());
  let mut error = empty_partial();
  error.stop_reason = StopReason::Error;
  timing.failed(&error);

  let entries = timing_entries(&log_path);
  assert_eq!(phases_of(&entries).join(","), "stream-done");
  assert_eq!(entries[0].get("outcome"), Some(&json!("done")));
}

/// TS `nextRequestSeq`: 1-based, one number per request shared by
/// every entry of that request.
#[test]
fn request_sequences_increment_per_request() {
  let dir = tempfile::tempdir().unwrap();
  let log_path = dir.path().join("logs/agent.jsonl");
  let wiring = wiring_at(dir.path());
  let mut first = start(Arc::clone(&wiring), "bench/bench-model");
  let mut second = start(Arc::clone(&wiring), "bench/bench-model");
  first.request_sent();
  second.request_sent();
  drop(second);
  first.done(&final_message());

  let entries = timing_entries(&log_path);
  assert_eq!(
    phases_of(&entries).join(","),
    "request-sent,request-sent,stream-done"
  );
  assert_eq!(entries[0].get("requestSeq"), Some(&json!(1)));
  assert_eq!(entries[1].get("requestSeq"), Some(&json!(2)));
  assert_eq!(entries[2].get("requestSeq"), Some(&json!(1)));
}

/// TS `truthyEnvFlag` parsing (the env values that count as on).
#[test]
fn truthy_env_flag_follows_the_offline_convention() {
  assert!(!truthy_env_flag(None));
  assert!(!truthy_env_flag(Some("")));
  assert!(!truthy_env_flag(Some("0")));
  assert!(!truthy_env_flag(Some("no")));
  assert!(!truthy_env_flag(Some("off")));
  assert!(truthy_env_flag(Some("1")));
  assert!(truthy_env_flag(Some("true")));
  assert!(truthy_env_flag(Some("yes")));
  assert!(truthy_env_flag(Some("YES")));
  assert!(truthy_env_flag(Some("True")));
}

/// The env half of `enabled` (serialized on the env lock: the process
/// env is global), plus the settings half.
#[test]
fn the_env_override_enables_request_timing() {
  let _env = REQUEST_TIMING_ENV_LOCK
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  std::env::remove_var(REQUEST_TIMING_ENV);
  assert!(!RequestTimingWiring::enabled(false));
  assert!(RequestTimingWiring::enabled(true));
  std::env::set_var(REQUEST_TIMING_ENV, "1");
  assert!(RequestTimingWiring::enabled(false));
  std::env::set_var(REQUEST_TIMING_ENV, "0");
  assert!(!RequestTimingWiring::enabled(false));
  std::env::remove_var(REQUEST_TIMING_ENV);
}
