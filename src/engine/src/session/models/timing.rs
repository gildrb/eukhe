use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use eukhe_types::pi_ai::{AssistantMessage, AssistantMessageEvent, StopReason};
use serde_json::{json, Map, Value};

use crate::session::agent_log::{AgentLog, AgentLogLevel};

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
    ["done", "aborted", "failed"][self as usize]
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
#[path = "timing_tests.rs"]
mod tests;
