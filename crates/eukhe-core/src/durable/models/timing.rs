use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use eukhe_types::pi_ai::{AssistantMessage, AssistantMessageEvent, StopReason};
use serde_json::{json, Map, Value};

use crate::agent_log::{AgentLog, AgentLogLevel};

/// TS `REQUEST_TIMING_ENV`: the env override (inherited by daemon workers).
const REQUEST_TIMING_ENV: &str = "EUKHE_REQUEST_TIMING";

/// TS log component: `getLogger("coding-agent.request-timing")`.
const LOG_COMPONENT: &str = "coding-agent.request-timing";

/// Truthy follows the `EUKHE_OFFLINE`/`EUKHE_TIMING` convention: 1/true/yes
/// (TS `truthyEnvFlag`).
fn truthy_env_flag(value: Option<&str>) -> bool {
  let Some(value) = value else {
    return false;
  };
  let normalized = value.to_ascii_lowercase();
  normalized == "1" || normalized == "true" || normalized == "yes"
}

/// Per-agent-dir timing state: the shared JSONL log the entries go to and
/// the request-sequence counter (minus the loop correlation slots this
/// seam cannot observe).
pub(crate) struct RequestTimingWiring {
  log: AgentLog,
  request_seq: AtomicU64,
}

impl RequestTimingWiring {
  /// New wiring: entries go to `<agentDir>/logs/agent.jsonl`.
  #[must_use]
  pub(crate) fn new(agent_dir: &Path) -> Self {
    Self {
      log: AgentLog::new(agent_dir, LOG_COMPONENT),
      request_seq: AtomicU64::new(0),
    }
  }

  /// Request timing is on when either the settings flag
  /// (`"requestTiming": true`) or the env override is set (TS
  /// `isRequestTimingEnabled`). The env half is read live so the flag
  /// can change without a restart.
  #[must_use]
  pub(crate) fn enabled(settings_flag: bool) -> bool {
    settings_flag || truthy_env_flag(std::env::var(REQUEST_TIMING_ENV).ok().as_deref())
  }

  /// TS `nextRequestSeq`: 1-based, one number per request, shared by
  /// every entry of one request.
  fn next_request_seq(&self) -> u64 {
    self.request_seq.fetch_add(1, Ordering::Relaxed) + 1
  }

  /// Info-level entry (TS `Logger.info`).
  fn info(&self, msg: &str, fields: Map<String, Value>) {
    self.log.log(AgentLogLevel::Info, msg, fields);
  }
}

/// The summary outcome (TS `emitSummary(outcome: "done" | "aborted" |
/// "failed")`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
  Done,
  Aborted,
  Failed,
}

impl Outcome {
  fn as_str(self) -> &'static str {
    ["done", "aborted", "failed"][self as usize]
  }
}

/// Mutable phase clock for one provider request (TS `RequestTiming`,
/// created at its streamFn seam). Phase transitions are
/// logged as they happen so a hung request shows the last completed phase
/// in the live log. Create only on the enabled path; one per request.
pub(crate) struct RequestTiming {
  wiring: Arc<RequestTimingWiring>,
  /// The request's model identity (`RequestInfo.model`; the provider,
  /// api, and session fields TS reads off its stream options
  /// are not observable at this seam and stay omitted, exactly like
  /// TS omits empty ones).
  model: String,
  request_seq: u64,
  started_at: Instant,
  request_sent_at: Option<Instant>,
  first_byte_at: Option<Instant>,
  first_token_at: Option<Instant>,
  summary_emitted: bool,
}

/// Create one request's clock and take its sequence number.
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
  /// request-sent: the request is dispatched to the provider (the old
  /// engine's payload-hook mark). Measured from the clock's creation,
  /// since the prompt-built timestamp lives above this seam.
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

  /// Observe one streamed event: first-byte on the start event (the old
  /// engine marked it on the HTTP response hook, with the start event as
  /// its fallback — this seam sees only the stream, so the start event
  /// is the mark), first-token on the first thinking/text/toolcall start
  /// or delta (TS `FIRST_TOKEN_EVENT_TYPES`). Every other event carries
  /// no phase of its own; terminal events are the caller's `done` /
  /// `failed` calls.
  pub(crate) fn event(&mut self, event: &AssistantMessageEvent) {
    if is_request_timing_first_token_event(event) {
      self.mark_first_token();
    }
    if matches!(event, AssistantMessageEvent::Start { .. }) {
      self.mark_first_byte();
    }
  }

  /// first-byte: the provider's stream opened (provider TTFB complete).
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

  /// first-content-token: first streamed content block (thinking/text/
  /// toolcall), which clears the TUI Waiting state.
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

  /// Terminal success (the stream's done event): emit the stream-done
  /// summary with the final message's usage, stop reason, and error
  /// message. Safe to call once; later calls are ignored.
  pub(crate) fn done(&mut self, message: &AssistantMessage) {
    self.emit_summary(Outcome::Done, message);
  }

  /// Terminal failure before or without a done (the stream's error
  /// event, or a request the provider rejected): emit the failed
  /// summary. An aborted stop reason reports as aborted, exactly like
  /// the TS error-event arm.
  pub(crate) fn failed(&mut self, error: &AssistantMessage) {
    let outcome = if error.stop_reason == StopReason::Aborted {
      Outcome::Aborted
    } else {
      Outcome::Failed
    };
    self.emit_summary(outcome, error);
  }

  /// Emit the summary with every known phase delta (TS `emitSummary`).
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

  /// TS `emit`: phase entry with the request sequence and model identity.
  fn emit(&self, msg: &str, mut fields: Map<String, Value>) {
    fields.insert("requestSeq".to_string(), json!(self.request_seq));
    fields.insert("model".to_string(), json!(self.model));
    self.wiring.info(msg, fields);
  }
}

/// First streamed content events (TS `FIRST_TOKEN_EVENT_TYPES`):
/// thinking/text/toolcall starts and deltas.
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

/// `performance.now()` delta in milliseconds.
fn elapsed_ms(from: Instant, to: Instant) -> f64 {
  (to - from).as_secs_f64() * 1000.0
}

/// TS `roundMs`: one decimal of precision.
fn round_ms(delta_ms: f64) -> f64 {
  (delta_ms * 10.0).round() / 10.0
}

#[cfg(test)]
#[path = "timing_tests.rs"]
mod tests;
