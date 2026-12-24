use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use eukhe_types::pi_ai::{AssistantMessage, AssistantMessageEvent, StopReason};
use serde_json::{json, Map, Value};

use crate::agent_log::{AgentLog, AgentLogLevel};

const REQUEST_TIMING_ENV: &str = "EUKHE_REQUEST_TIMING";

const LOG_COMPONENT: &str = "coding-agent.request-timing";

fn truthy_env_flag(value: Option<&str>) -> bool {
  let Some(value) = value else {
    return false;
  };
  let normalized = value.to_ascii_lowercase();
  normalized == "1" || normalized == "true" || normalized == "yes"
}

pub(crate) struct RequestTimingWiring {
  log: AgentLog,
  request_seq: AtomicU64,
}

impl RequestTimingWiring {
  #[must_use]
  pub(crate) fn new(agent_dir: &Path) -> Self {
    Self {
      log: AgentLog::new(agent_dir, LOG_COMPONENT),
      request_seq: AtomicU64::new(0),
    }
  }

  #[must_use]
  pub(crate) fn enabled(settings_flag: bool) -> bool {
    settings_flag || truthy_env_flag(std::env::var(REQUEST_TIMING_ENV).ok().as_deref())
  }

  fn next_request_seq(&self) -> u64 {
    self.request_seq.fetch_add(1, Ordering::Relaxed) + 1
  }

  fn info(&self, msg: &str, fields: Map<String, Value>) {
    self.log.log(AgentLogLevel::Info, msg, fields);
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
  Done,
  Aborted,
  Failed,
}

impl Outcome {
  fn as_str(self) -> &'static str {
    match self {
      Outcome::Done => "done",
      Outcome::Aborted => "aborted",
      Outcome::Failed => "failed",
    }
  }
}

pub(crate) struct RequestTiming {
  wiring: Arc<RequestTimingWiring>,
  model: String,
  request_seq: u64,
  started_at: Instant,
  request_sent_at: Option<Instant>,
  first_byte_at: Option<Instant>,
  first_token_at: Option<Instant>,
  summary_emitted: bool,
}

#[must_use]
pub(crate) fn start(wiring: Arc<RequestTimingWiring>, model: &str) -> RequestTiming {
  let request_seq = wiring.next_request_seq();
  RequestTiming {
    wiring,
    model: model.to_string(),
    request_seq,
    started_at: Instant::now(),
    request_sent_at: None,
    first_byte_at: None,
    first_token_at: None,
    summary_emitted: false,
  }
}

impl RequestTiming {
  pub(crate) fn request_sent(&mut self) {
    if self.request_sent_at.is_some() {
      return;
    }
    let now = Instant::now();
    self.request_sent_at = Some(now);
    let phase_ms = round_ms(elapsed_ms(self.started_at, now));
    let mut fields = Map::new();
    fields.insert("phase".to_string(), json!("request-sent"));
    fields.insert("phaseMs".to_string(), json!(phase_ms));
    self.emit("request timing", fields);
  }

  pub(crate) fn event(&mut self, event: &AssistantMessageEvent) {
    if is_request_timing_first_token_event(event) {
      self.mark_first_token();
    }
    if matches!(event, AssistantMessageEvent::Start { .. }) {
      self.mark_first_byte();
    }
  }

  fn mark_first_byte(&mut self) {
    if self.first_byte_at.is_some() {
      return;
    }
    let now = Instant::now();
    self.first_byte_at = Some(now);
    let from = self.request_sent_at.unwrap_or(self.started_at);
    let phase_ms = round_ms(elapsed_ms(from, now));
    let mut fields = Map::new();
    fields.insert("phase".to_string(), json!("first-byte"));
    fields.insert("phaseMs".to_string(), json!(phase_ms));
    if self.request_sent_at.is_none() {
      fields.insert("phaseFrom".to_string(), json!("prompt-built"));
    }
    self.emit("request timing", fields);
  }

  fn mark_first_token(&mut self) {
    if self.first_token_at.is_some() {
      return;
    }
    let now = Instant::now();
    self.first_token_at = Some(now);
    let from = self
      .first_byte_at
      .or(self.request_sent_at)
      .unwrap_or(self.started_at);
    let phase_ms = round_ms(elapsed_ms(from, now));
    let mut fields = Map::new();
    fields.insert("phase".to_string(), json!("first-token"));
    fields.insert("phaseMs".to_string(), json!(phase_ms));
    self.emit("request timing", fields);
  }

  pub(crate) fn done(&mut self, message: &AssistantMessage) {
    self.emit_summary(Outcome::Done, message);
  }

  pub(crate) fn failed(&mut self, error: &AssistantMessage) {
    let outcome = if error.stop_reason == StopReason::Aborted {
      Outcome::Aborted
    } else {
      Outcome::Failed
    };
    self.emit_summary(outcome, error);
  }

  fn emit_summary(&mut self, outcome: Outcome, message: &AssistantMessage) {
    if self.summary_emitted {
      return;
    }
    self.summary_emitted = true;
    let done_at = Instant::now();
    let mut phases = Map::new();
    if let Some(sent) = self.request_sent_at {
      phases.insert(
        "promptBuiltToRequestSentMs".to_string(),
        json!(round_ms(elapsed_ms(self.started_at, sent))),
      );
    }
    if let (Some(sent), Some(first_byte)) = (self.request_sent_at, self.first_byte_at) {
      phases.insert(
        "requestSentToFirstByteMs".to_string(),
        json!(round_ms(elapsed_ms(sent, first_byte))),
      );
    }
    let first_token_from = self.first_byte_at.or(self.request_sent_at);
    if let (Some(first_token), Some(from)) = (self.first_token_at, first_token_from) {
      phases.insert(
        "firstByteToFirstTokenMs".to_string(),
        json!(round_ms(elapsed_ms(from, first_token))),
      );
    }
    if let Some(first_token) = self.first_token_at {
      phases.insert(
        "firstTokenToStreamDoneMs".to_string(),
        json!(round_ms(elapsed_ms(first_token, done_at))),
      );
    }
    let mut fields = Map::new();
    fields.insert("phase".to_string(), json!("stream-done"));
    fields.insert("requestSeq".to_string(), json!(self.request_seq));
    fields.insert("outcome".to_string(), json!(outcome.as_str()));
    fields.insert("model".to_string(), json!(self.model));
    fields.insert("phases".to_string(), Value::Object(phases));
    fields.insert(
      "totalMs".to_string(),
      json!(round_ms(elapsed_ms(self.started_at, done_at))),
    );
    fields.insert(
      "stopReason".to_string(),
      json!(message.stop_reason.as_str()),
    );
    if let Some(error_message) = &message.error_message {
      fields.insert("errorMessage".to_string(), json!(error_message));
    }
    let usage = &message.usage;
    fields.insert(
      "usage".to_string(),
      json!({
          "input": usage.input,
          "output": usage.output,
          "cacheRead": usage.cache_read,
          "cacheWrite": usage.cache_write,
      }),
    );
    self.wiring.info("request timing summary", fields);
  }

  fn emit(&self, msg: &str, mut fields: Map<String, Value>) {
    fields.insert("requestSeq".to_string(), json!(self.request_seq));
    fields.insert("model".to_string(), json!(self.model));
    self.wiring.info(msg, fields);
  }
}

fn is_request_timing_first_token_event(event: &AssistantMessageEvent) -> bool {
  matches!(
    event,
    AssistantMessageEvent::TextStart { .. }
      | AssistantMessageEvent::TextDelta { .. }
      | AssistantMessageEvent::ThinkingStart { .. }
      | AssistantMessageEvent::ThinkingDelta { .. }
      | AssistantMessageEvent::ToolCallStart { .. }
      | AssistantMessageEvent::ToolCallDelta { .. }
  )
}

fn elapsed_ms(from: Instant, to: Instant) -> f64 {
  (to - from).as_secs_f64() * 1000.0
}

fn round_ms(delta_ms: f64) -> f64 {
  (delta_ms * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
  use super::*;
  use eukhe_types::pi_ai::{
    Api, AssistantContentBlock, KnownApi, ProviderId, ThinkingContent, Usage, UsageCost,
  };

  static REQUEST_TIMING_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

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
}
