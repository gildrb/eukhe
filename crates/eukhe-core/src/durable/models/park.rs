use eukhe_durable::documents::ConversationDoc;
use eukhe_durable::types::LatestFork;
use eukhe_types::pi_ai::{AssistantMessage, AssistantMessageDiagnostic};
use serde::{Deserialize, Serialize};

use crate::durable::{v1_doc, Checkpoint};

pub const PROVIDER_RESUME_GRACE_MS: u64 = 30_000;

pub const MAX_PROVIDER_PAUSE_MS: u64 = 7 * 86_400_000;

pub const PROVIDER_QUOTA_PARK_ENTRY: &str = "provider_quota_park";

pub const PROVIDER_QUOTA_RESUME_ENTRY: &str = "provider_quota_resume";

pub const QUOTA_RESUME_CRON_LABEL: &str = "quota-resume";

pub const QUOTA_RESUME_MARKER_TEXT: &str = "<provider_quota_resumed>\nThe provider usage limit that paused this session has been reported as reset; this resume is automatic (retry.provider.waitForUsage.pauseUntilReset). Continue the interrupted task from where it stopped.\n</provider_quota_resumed>";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderParkPolicy {
  pub pause_until_reset: bool,
  pub max_pause_ms: u64,
  pub max_parks: u32,
}

pub const DEFAULT_PROVIDER_PARK_POLICY: ProviderParkPolicy = ProviderParkPolicy {
  pause_until_reset: true,
  max_pause_ms: 86_400_000,
  max_parks: 8,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoParkReason {
  Disabled,
  ParkBudget,
  NoReset,
  Deadline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParkEnd {
  Reset,
  MaxPause,
  Deadline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderParkDecision {
  Park { resume_after_ms: u64, end: ParkEnd },
  None { reason: NoParkReason },
}

#[must_use]
pub fn provider_park_decision(
  parks_used: u32,
  reset_ms: Option<u64>,
  time_left_ms: Option<u64>,
  policy: &ProviderParkPolicy,
) -> ProviderParkDecision {
  if !policy.pause_until_reset {
    return ProviderParkDecision::None {
      reason: NoParkReason::Disabled,
    };
  }
  if parks_used >= policy.max_parks {
    return ProviderParkDecision::None {
      reason: NoParkReason::ParkBudget,
    };
  }
  let Some(reset_ms) = reset_ms else {
    return ProviderParkDecision::None {
      reason: NoParkReason::NoReset,
    };
  };
  if time_left_ms == Some(0) {
    return ProviderParkDecision::None {
      reason: NoParkReason::Deadline,
    };
  }
  let (resume_after_ms, end) = [
    (
      policy.max_pause_ms.min(MAX_PROVIDER_PAUSE_MS),
      ParkEnd::MaxPause,
    ),
    (time_left_ms.unwrap_or(u64::MAX), ParkEnd::Deadline),
  ]
  .into_iter()
  .fold(
    (
      reset_ms.saturating_add(PROVIDER_RESUME_GRACE_MS),
      ParkEnd::Reset,
    ),
    |first, next| if next.0 < first.0 { next } else { first },
  );
  ProviderParkDecision::Park {
    resume_after_ms,
    end,
  }
}

#[must_use]
pub fn span_text(ms: u64) -> String {
  const UNITS: [(u64, &str); 4] = [
    (86_400_000, "d"),
    (3_600_000, "h"),
    (60_000, "min"),
    (1_000, "s"),
  ];
  let Some(first) = UNITS.iter().position(|(unit, _)| ms >= *unit) else {
    return format!("{ms} ms");
  };
  let (unit, name) = UNITS[first];
  let head = format!("{} {name}", ms / unit);
  match UNITS.get(first + 1) {
    Some((next, next_name)) if (ms % unit) / next > 0 => {
      format!("{head} {} {next_name}", (ms % unit) / next)
    }
    Some(_) | None => head,
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParkedWait {
  pub reset_ms: u64,
  pub retry_cap_ms: u64,
  pub park_ms: u64,
  pub end: ParkEnd,
  pub resume_at_ms: u64,
  pub wake: ParkWake,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParkWake {
  Scheduled,
  Resume(String),
  Unsaved,
}

fn stream_failure_diagnostic(message: &AssistantMessage) -> Option<&AssistantMessageDiagnostic> {
  message
    .diagnostics
    .as_ref()?
    .iter()
    .find(|diagnostic| diagnostic.kind.as_str() == "provider_stream_failure")
}

#[must_use]
pub fn is_quota_block_failure(message: &AssistantMessage) -> bool {
  stream_failure_diagnostic(message)
    .and_then(|diagnostic| diagnostic.details.as_ref())
    .and_then(|details| details.get("kind"))
    .and_then(serde_json::Value::as_str)
    == Some("rate_limit")
}

#[must_use]
pub fn quota_failure_reset_ms(message: &AssistantMessage) -> Option<u64> {
  stream_failure_diagnostic(message)?
    .details
    .as_ref()?
    .get("retryAfterMs")
    .and_then(serde_json::Value::as_u64)
}

fn iso_ms(resume_at_ms: u64) -> String {
  crate::session::manager::format_iso(i64::try_from(resume_at_ms).unwrap_or(i64::MAX))
}

fn park_end_text(wait: &ParkedWait) -> String {
  let park = span_text(wait.park_ms);
  match wait.end {
        ParkEnd::Reset => format!("the reset plus {}", span_text(PROVIDER_RESUME_GRACE_MS)),
        ParkEnd::MaxPause => format!(
            "{park}: retry.provider.waitForUsage.maxPauseMs caps one park; at the wake the session retries and parks again while the limit holds"
        ),
        ParkEnd::Deadline => format!("{park}: the run's time budget ends then"),
    }
}

fn park_wake_text(wake: &ParkWake) -> String {
  match wake {
        ParkWake::Scheduled => "and will resume automatically".to_owned(),
        ParkWake::Resume(id) => format!(
            "and stays parked: no scheduler runs here to wake it; `eukhe --resume {id}` continues it after then"
        ),
        ParkWake::Unsaved => {
            "and stays parked: no scheduler runs here to wake it, and the session is not saved"
                .to_owned()
        }
    }
}

#[must_use]
pub fn quota_parked_final_error(wait: &ParkedWait, error: &str) -> String {
  format!(
        "Provider requested a {} wait ({}s) before retrying, above retry.provider.maxRetryDelayMs={}ms. Session parked until {} ({}) {} (retry.provider.waitForUsage.pauseUntilReset): {error}",
        span_text(wait.reset_ms),
        wait.reset_ms.div_ceil(1000),
        wait.retry_cap_ms,
        iso_ms(wait.resume_at_ms),
        park_end_text(wait),
        park_wake_text(&wait.wake),
    )
}

#[must_use]
pub fn quota_already_parked_final_error(resume_at_ms: u64, error: &str) -> String {
  format!(
        "Session is parked until {} waiting for the provider usage reset; this turn ended without a retry: {error}",
        iso_ms(resume_at_ms)
    )
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParkDocState {
  pub resume_at_ms: u64,
  pub park_count: u32,
  pub job_id: Option<String>,
  pub provider: Option<String>,
  pub wake_retries: u32,
}

pub static PARK_DOC: ConversationDoc<ParkDocState> =
  v1_doc("eukhe.quota_park", LatestFork::Initial, Checkpoint::Never);

#[must_use]
pub fn park_entry_data(
  resume_at_ms: u64,
  park_count: u32,
  job_id: Option<&str>,
  provider: Option<&str>,
) -> serde_json::Value {
  serde_json::json!({
      "resumeAt": iso_ms(resume_at_ms),
      "parkCount": park_count,
      "jobId": job_id,
      "provider": provider,
  })
}

#[must_use]
pub fn resume_entry_data(outcome: &str) -> serde_json::Value {
  serde_json::json!({ "outcome": outcome })
}

#[cfg(test)]
mod tests {
  use super::*;
  use eukhe_types::pi_ai::{Api, DiagnosticKind, JsonObject, ProviderId, StopReason, Usage};

  fn failure_with_details(details: JsonObject) -> AssistantMessage {
    AssistantMessage {
      content: Vec::new(),
      api: Api::parse("faux"),
      provider: ProviderId::parse("faux"),
      model: "faux-1".into(),
      response_model: None,
      response_id: None,
      provider_thinking_level: None,
      thinking_level: None,
      diagnostics: Some(vec![AssistantMessageDiagnostic {
        kind: DiagnosticKind::ProviderStreamFailure,
        error: None,
        details: Some(details),
      }]),
      usage: Usage::default(),
      stop_reason: StopReason::Error,
      deferred: None,
      error_message: Some("429 rate limit".to_owned()),
      raw_stop_reason: None,
      end_turn: None,
      timestamp: 0,
      duration_ms: None,
      timing: None,
    }
  }

  fn quota_failure(reset_ms: Option<u64>) -> AssistantMessage {
    let mut details = JsonObject::new();
    details.insert("kind".to_owned(), serde_json::json!("rate_limit"));
    if let Some(reset_ms) = reset_ms {
      details.insert("retryAfterMs".to_owned(), serde_json::json!(reset_ms));
    }
    failure_with_details(details)
  }

  fn overload_failure() -> AssistantMessage {
    let mut details = JsonObject::new();
    details.insert("kind".to_owned(), serde_json::json!("overloaded"));
    let mut message = failure_with_details(details);
    message.error_message = Some("503 overloaded".to_owned());
    message
  }

  #[test]
  fn parks_until_the_reported_reset_plus_grace() {
    assert_eq!(
      provider_park_decision(0, Some(3_600_000), None, &DEFAULT_PROVIDER_PARK_POLICY),
      ProviderParkDecision::Park {
        resume_after_ms: 3_600_000 + PROVIDER_RESUME_GRACE_MS,
        end: ParkEnd::Reset,
      }
    );
  }

  #[test]
  fn clamps_a_long_horizon_reset_to_the_pause_ceiling() {
    assert_eq!(
      provider_park_decision(
        0,
        Some(90 * 86_400_000),
        None,
        &DEFAULT_PROVIDER_PARK_POLICY
      ),
      ProviderParkDecision::Park {
        resume_after_ms: DEFAULT_PROVIDER_PARK_POLICY.max_pause_ms,
        end: ParkEnd::MaxPause,
      }
    );
  }

  #[test]
  fn declines_when_disabled_spent_or_resetless() {
    assert_eq!(
      provider_park_decision(
        0,
        Some(1000),
        None,
        &ProviderParkPolicy {
          pause_until_reset: false,
          ..DEFAULT_PROVIDER_PARK_POLICY
        }
      ),
      ProviderParkDecision::None {
        reason: NoParkReason::Disabled
      }
    );
    assert_eq!(
      provider_park_decision(
        DEFAULT_PROVIDER_PARK_POLICY.max_parks,
        Some(1000),
        None,
        &DEFAULT_PROVIDER_PARK_POLICY
      ),
      ProviderParkDecision::None {
        reason: NoParkReason::ParkBudget
      }
    );
    assert_eq!(
      provider_park_decision(0, None, None, &DEFAULT_PROVIDER_PARK_POLICY),
      ProviderParkDecision::None {
        reason: NoParkReason::NoReset
      }
    );
  }

  #[test]
  fn classifies_quota_failures_by_diagnostic_kind() {
    assert!(is_quota_block_failure(&quota_failure(Some(1000))));
    assert!(!is_quota_block_failure(&overload_failure()));
    assert_eq!(
      quota_failure_reset_ms(&quota_failure(Some(1000))),
      Some(1000)
    );
    assert_eq!(quota_failure_reset_ms(&quota_failure(None)), None);
    assert_eq!(quota_failure_reset_ms(&overload_failure()), None);
  }

  #[test]
  fn spans_read_in_their_two_largest_units() {
    assert_eq!(
      [
        450_144_000,
        86_400_000,
        9_000_000,
        3_630_000,
        90_000,
        45_000,
        999
      ]
      .map(span_text),
      [
        "5 d 5 h",
        "1 d",
        "2 h 30 min",
        "1 h",
        "1 min 30 s",
        "45 s",
        "999 ms"
      ]
    );
  }

  #[test]
  fn a_capped_park_names_the_providers_wait_and_the_cap() {
    let wait = ParkedWait {
      reset_ms: 450_144_000,
      retry_cap_ms: 60_000,
      park_ms: 86_400_000,
      end: ParkEnd::MaxPause,
      resume_at_ms: 1_794_866_255_894,
      wake: ParkWake::Scheduled,
    };
    assert_eq!(
            quota_parked_final_error(&wait, "429 rate limit"),
            "Provider requested a 5 d 5 h wait (450144s) before retrying, above retry.provider.maxRetryDelayMs=60000ms. Session parked until 2026-11-16T21:57:35.894Z (1 d: retry.provider.waitForUsage.maxPauseMs caps one park; at the wake the session retries and parks again while the limit holds) and will resume automatically (retry.provider.waitForUsage.pauseUntilReset): 429 rate limit"
        );
  }

  #[test]
  fn an_unscheduled_park_says_how_the_session_continues() {
    let wait = |wake| ParkedWait {
      reset_ms: 3_600_000,
      retry_cap_ms: 60_000,
      park_ms: 3_630_000,
      end: ParkEnd::Reset,
      resume_at_ms: 1_794_866_255_894,
      wake,
    };
    assert_eq!(
            [ParkWake::Resume("0198f000".to_owned()), ParkWake::Unsaved]
                .map(|wake| quota_parked_final_error(&wait(wake), "429")),
            [
                "Provider requested a 1 h wait (3600s) before retrying, above retry.provider.maxRetryDelayMs=60000ms. Session parked until 2026-11-16T21:57:35.894Z (the reset plus 30 s) and stays parked: no scheduler runs here to wake it; `eukhe --resume 0198f000` continues it after then (retry.provider.waitForUsage.pauseUntilReset): 429",
                "Provider requested a 1 h wait (3600s) before retrying, above retry.provider.maxRetryDelayMs=60000ms. Session parked until 2026-11-16T21:57:35.894Z (the reset plus 30 s) and stays parked: no scheduler runs here to wake it, and the session is not saved (retry.provider.waitForUsage.pauseUntilReset): 429",
            ]
        );
  }

  #[test]
  fn parked_sentences_name_the_resume_time() {
    let resume_at = 1_768_000_000_000_u64;
    let iso = crate::session::manager::format_iso(i64::try_from(resume_at).unwrap());
    let wait = |end| ParkedWait {
      reset_ms: 3_600_000,
      retry_cap_ms: 60_000,
      park_ms: 1_800_000,
      end,
      resume_at_ms: resume_at,
      wake: ParkWake::Scheduled,
    };
    assert_eq!(
            [ParkEnd::Reset, ParkEnd::Deadline].map(|end| quota_parked_final_error(&wait(end), "429")),
            [
                format!("Provider requested a 1 h wait (3600s) before retrying, above retry.provider.maxRetryDelayMs=60000ms. Session parked until {iso} (the reset plus 30 s) and will resume automatically (retry.provider.waitForUsage.pauseUntilReset): 429"),
                format!("Provider requested a 1 h wait (3600s) before retrying, above retry.provider.maxRetryDelayMs=60000ms. Session parked until {iso} (30 min: the run's time budget ends then) and will resume automatically (retry.provider.waitForUsage.pauseUntilReset): 429"),
            ]
        );
    let already = quota_already_parked_final_error(resume_at, "429");
    assert!(
      already.contains(&format!(
        "Session is parked until {iso} waiting for the provider usage reset"
      )),
      "{already}"
    );
  }

  #[test]
  fn entry_data_keeps_the_old_row_keys() {
    let resume_at = 1_768_000_000_000_u64;
    let iso = crate::session::manager::format_iso(i64::try_from(resume_at).unwrap());
    assert_eq!(
      park_entry_data(resume_at, 2, Some("job-7"), Some("local-inference")),
      serde_json::json!({
          "resumeAt": iso,
          "parkCount": 2,
          "jobId": "job-7",
          "provider": "local-inference",
      })
    );
    assert_eq!(
      resume_entry_data("wake"),
      serde_json::json!({ "outcome": "wake" })
    );
  }

  #[test]
  fn a_park_ends_by_the_runs_deadline() {
    let policy = &DEFAULT_PROVIDER_PARK_POLICY;
    assert_eq!(
      provider_park_decision(0, Some(3_600_000), Some(60_000), policy),
      ProviderParkDecision::Park {
        resume_after_ms: 60_000,
        end: ParkEnd::Deadline,
      }
    );
    assert_eq!(
      provider_park_decision(0, Some(1_000), Some(3_600_000), policy),
      ProviderParkDecision::Park {
        resume_after_ms: 1_000 + PROVIDER_RESUME_GRACE_MS,
        end: ParkEnd::Reset,
      }
    );
    assert_eq!(
      provider_park_decision(0, Some(1_000), Some(0), policy),
      ProviderParkDecision::None {
        reason: NoParkReason::Deadline
      }
    );
  }
}
