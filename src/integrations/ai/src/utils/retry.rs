use eukhe_bend::rules::err_text::{self, Rule};
use eukhe_bend::rules::retry::{self as rules, Facts, Wait, WaitInput};
use eukhe_bend::wire::NAT_MAX;
use eukhe_bend::{expect_core, Entry};
use eukhe_types::pi_ai::{
  AssistantMessage, AssistantMessageDiagnostic, DiagnosticCode, DiagnosticKind, StopReason,
  StreamFailureKind,
};

use super::js::number_to_js_string;
use super::stream_failure::RepeatedLines;

pub const QUOTA_PARK_DIAGNOSTIC: &str = "provider_quota_park";

pub const BUDGET_REFUSAL_DIAGNOSTIC: &str = "budget_refusal";

#[must_use]
pub fn is_budget_refusal(message: &AssistantMessage) -> bool {
  message
    .diagnostics
    .iter()
    .flatten()
    .any(|diagnostic| diagnostic.kind.as_str() == BUDGET_REFUSAL_DIAGNOSTIC)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetryDelay {
  pub base_delay_ms: f64,
  pub max_agent_delay_ms: Option<f64>,
}

pub const DEFAULT_MAX_AGENT_RETRY_DELAY_MS: f64 = 60_000.0;

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn whole_ms(ms: f64) -> u64 {
  ms.ceil().clamp(0.0, ms_f64(NAT_MAX)) as u64
}

#[allow(clippy::cast_precision_loss)] // At most 10^14-1: exact.
fn ms_f64(ms: u64) -> f64 {
  ms as f64
}

#[must_use]
pub fn server_retry_after_ms(message: &AssistantMessage) -> Option<f64> {
  message
    .diagnostics
    .iter()
    .flatten()
    .rev()
    .filter(|diagnostic| matches!(diagnostic.kind, DiagnosticKind::ProviderStreamFailure))
    .find_map(|diagnostic| {
      let delay = diagnostic.details.as_ref()?.get("retryAfterMs")?.as_f64()?;
      (delay.is_finite() && delay >= 0.0).then_some(delay)
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RetryWait {
  After(f64),
  Refused { server_ms: f64, cap_ms: f64 },
}

impl RetryWait {
  #[must_use]
  pub fn refusal(server_ms: f64, cap_ms: f64, error: &str) -> String {
    format!(
      "Server requested {}s retry delay (max: {}s). {error}",
      number_to_js_string((server_ms / 1000.0).ceil()),
      number_to_js_string((cap_ms / 1000.0).ceil()),
    )
  }
}

#[must_use]
pub fn retry_wait(policy: RetryDelay, attempt: u32, message: &AssistantMessage) -> RetryWait {
  let input = WaitInput {
    base_ms: whole_ms(policy.base_delay_ms),
    attempt,
    cap_ms: whole_ms(
      policy
        .max_agent_delay_ms
        .unwrap_or(DEFAULT_MAX_AGENT_RETRY_DELAY_MS),
    ),
    draw: rand::random::<u64>() >> 18,
    server_ms: server_retry_after_ms(message).map(whole_ms),
  };
  match expect_core(Entry::Retry, rules::wait(input)) {
    Wait::After(ms) => RetryWait::After(ms_f64(ms)),
    Wait::Refused { server_ms, cap_ms } => RetryWait::Refused {
      server_ms: ms_f64(server_ms),
      cap_ms: ms_f64(cap_ms),
    },
  }
}

fn newest_stream_failure(message: &AssistantMessage) -> Option<&AssistantMessageDiagnostic> {
  message
    .diagnostics
    .iter()
    .flatten()
    .rev()
    .find(|diagnostic| matches!(diagnostic.kind, DiagnosticKind::ProviderStreamFailure))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelRefusal {
  Unsupported,
  NotFound,
}

impl ModelRefusal {
  #[must_use]
  pub fn of(message: &AssistantMessage) -> Option<Self> {
    if message.stop_reason != StopReason::Error {
      return None;
    }
    let diagnostic = newest_stream_failure(message)?;
    let details = diagnostic.details.as_ref();
    let code = match diagnostic
      .error
      .as_ref()
      .and_then(|error| error.code.as_ref())
    {
      Some(DiagnosticCode::String(code)) => Some(code.as_str()),
      _ => details.and_then(|details| details.get("providerErrorType")?.as_str()),
    };
    match code {
      Some("model_not_supported" | "unsupported_model") => Some(Self::Unsupported),
      Some("model_not_found" | "not_found_error" | "not_found") => Some(Self::NotFound),
      _ if details.and_then(|details| details.get("status")?.as_u64()) == Some(404) => {
        Some(Self::NotFound)
      }
      _ => None,
    }
  }
}

#[must_use]
pub fn repeated_lines(message: &AssistantMessage) -> Option<RepeatedLines> {
  let repeated = newest_stream_failure(message)?
    .details
    .as_ref()?
    .get("repeated")?;
  serde_json::from_value(repeated.clone()).ok()
}

#[must_use]
pub fn stalled_idle_ms(message: &AssistantMessage) -> Option<u64> {
  let details = newest_stream_failure(message)?.details.as_ref()?;
  let stalled = details.get("kind")?.as_str()? == StreamFailureKind::StreamStalled.as_str();
  stalled
    .then(|| details.get("idleTimeoutMs")?.as_u64())
    .flatten()
}

#[must_use]
pub fn is_stream_cut(message: &AssistantMessage) -> bool {
  let Some(facts) = FailureFacts::of(message).filter(|facts| facts.status.is_none()) else {
    return false;
  };
  let cut_kind = matches!(
    facts.kind,
    None | Some(StreamFailureKind::StreamDrop | StreamFailureKind::Unknown)
  );
  let drop = matches!(facts.kind, Some(StreamFailureKind::StreamDrop));
  cut_kind && (drop || facts.transient_text)
}

// Independent facts the classifier reads one by one, not a state machine.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FailureFacts {
  pub parked: bool,
  pub budget: bool,
  pub limit: bool,
  pub status: Option<u16>,
  pub kind: Option<StreamFailureKind>,
  pub transient_text: bool,
}

impl FailureFacts {
  #[must_use]
  pub fn of(message: &AssistantMessage) -> Option<Self> {
    if message.stop_reason != StopReason::Error {
      return None;
    }
    let parked = message
      .diagnostics
      .iter()
      .flatten()
      .any(|diagnostic| diagnostic.kind.as_str() == QUOTA_PARK_DIAGNOSTIC);
    let budget = is_budget_refusal(message);
    let failure = newest_stream_failure(message).and_then(|failure| failure.details.as_ref());
    let text = message.error_message.as_deref().unwrap_or_default();
    let error_type = failure
      .and_then(|details| details.get("providerErrorType")?.as_str())
      .unwrap_or_default();
    let evidence = [text, error_type];
    let limit = err_text::holds(Rule::Limit, &evidence);
    let status = failure
      .and_then(|details| details.get("status")?.as_u64())
      .and_then(|status| u16::try_from(status).ok());
    let kind = failure
      .and_then(|details| details.get("kind")?.as_str())
      .and_then(StreamFailureKind::parse);
    Some(Self {
      parked,
      budget,
      limit,
      status,
      kind,
      transient_text: err_text::holds(Rule::Transient, &evidence),
    })
  }

  #[must_use]
  pub fn retryable(self) -> bool {
    if self.budget {
      return false;
    }
    let facts = Facts {
      parked: self.parked,
      limit: self.limit,
      status: self.status,
      kind: self.kind,
      transient_text: self.transient_text,
    };
    expect_core(Entry::Retry, rules::retryable(facts))
  }
}

#[must_use]
pub fn is_retryable_assistant_error(message: &AssistantMessage) -> bool {
  FailureFacts::of(message).is_some_and(FailureFacts::retryable)
}

#[test]
fn server_delay_uses_the_latest_valid_nonnegative_milliseconds() {
  use crate::utils::test_support::faux_stop_message;
  use eukhe_types::pi_ai::AssistantMessageDiagnostic;

  let mut message = faux_stop_message(StopReason::Error, Some("limited"));
  let failure = |delay: f64| AssistantMessageDiagnostic {
    kind: DiagnosticKind::ProviderStreamFailure,
    error: None,
    details: Some(serde_json::Map::from_iter([(
      "retryAfterMs".to_owned(),
      delay.into(),
    )])),
  };
  for invalid in [-0.5, f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
    message.diagnostics = Some(vec![failure(invalid)]);
    assert_eq!(server_retry_after_ms(&message), None);
  }
  for valid in [0.0, 0.5, 1_500.25] {
    message.diagnostics = Some(vec![failure(100.0), failure(valid), failure(-1.0)]);
    assert_eq!(server_retry_after_ms(&message), Some(valid));
  }
}

#[cfg(test)]
mod tests;
