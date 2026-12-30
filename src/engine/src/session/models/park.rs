use eukhe_durable::documents::ConversationDoc;
use eukhe_durable::types::LatestFork;
use eukhe_types::pi_ai::{AssistantMessage, AssistantMessageDiagnostic};
use serde::{Deserialize, Serialize};

use crate::storage::{v1_doc, Checkpoint};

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
  let diagnostic = stream_failure_diagnostic(message)?;
  let details = diagnostic.details.as_ref()?;
  details
    .get("retryAfterMs")
    .and_then(serde_json::Value::as_u64)
}

fn iso_ms(resume_at_ms: u64) -> String {
  crate::storage::history::manager::format_iso(i64::try_from(resume_at_ms).unwrap_or(i64::MAX))
}

fn park_end_text(wait: &ParkedWait) -> String {
  let park = span_text(wait.park_ms);
  if let ParkEnd::Reset = wait.end {
    format!("the reset plus {}", span_text(PROVIDER_RESUME_GRACE_MS))
  } else if let ParkEnd::MaxPause = wait.end {
    format!(
      "{park}: retry.provider.waitForUsage.maxPauseMs caps one park; at the wake the session retries and parks again while the limit holds"
    )
  } else {
    format!("{park}: the run's time budget ends then")
  }
}

fn park_wake_text(wake: &ParkWake) -> String {
  if let ParkWake::Scheduled = wake {
    "and will resume automatically".to_owned()
  } else if let ParkWake::Resume(id) = wake {
    format!(
      "and stays parked: no scheduler runs here to wake it; `eukhe --resume {id}` continues it after then"
    )
  } else {
    "and stays parked: no scheduler runs here to wake it, and the session is not saved".to_owned()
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
#[path = "park_tests.rs"]
mod tests;
