use eukhe_durable::documents::ConversationDoc;
use eukhe_durable::types::LatestFork;
use eukhe_types::pi_ai::{AssistantMessage, AssistantMessageDiagnostic};
use serde::{Deserialize, Serialize};

use crate::durable::{v1_doc, Checkpoint};

/// Parks wake slightly after the reported reset so the window has actually
/// rolled over (TS `PROVIDER_RESUME_GRACE_MS`).
pub const PROVIDER_RESUME_GRACE_MS: u64 = 30_000;

/// Upper clamp for the configured park bound: one week per park, so
/// long-horizon resets still get probed (TS `MAX_PROVIDER_PAUSE_MS`).
pub const MAX_PROVIDER_PAUSE_MS: u64 = 7 * 86_400_000;

/// Transcript row recorded when a quota-blocked session parks until the
/// provider reset (TS `QUOTA_PARK_CUSTOM_ENTRY_TYPE`).
pub const PROVIDER_QUOTA_PARK_ENTRY: &str = "provider_quota_park";

/// Transcript row recorded when a parked session resumes (or when a wake had
/// to be dropped) (TS `QUOTA_RESUME_CUSTOM_ENTRY_TYPE`).
pub const PROVIDER_QUOTA_RESUME_ENTRY: &str = "provider_quota_resume";

/// Label for the durable one-shot wake that resumes a parked session (TS
/// `QUOTA_RESUME_CRON_LABEL`).
pub const QUOTA_RESUME_CRON_LABEL: &str = "quota-resume";

/// In-context marker delivered on resume (TS `QUOTA_RESUME_MARKER_TEXT`):
/// tells the model the pause happened and that it should continue the
/// interrupted task. The same text is the durable wake job's prompt, so
/// scheduler-delivered resumes read identically.
pub const QUOTA_RESUME_MARKER_TEXT: &str = "<provider_quota_resumed>\nThe provider usage limit that paused this session has been reported as reset; this resume is automatic (retry.provider.waitForUsage.pauseUntilReset). Continue the interrupted task from where it stopped.\n</provider_quota_resumed>";

/// The quota-park policy (TS `ProviderWaitPolicy`'s park keys, settings
/// `retry.provider.waitForUsage`): whether resets beyond the bounded wait
/// park the session, the per-park ceiling, and the per-episode park budget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderParkPolicy {
  /// Park sessions for provider-reported resets beyond the bounded wait.
  /// Default true; `false` restores the pre-park immediate abort.
  pub pause_until_reset: bool,
  /// Abort bound: maximum single park duration. Default 24h; values above
  /// [`MAX_PROVIDER_PAUSE_MS`] are clamped so long-horizon resets still
  /// get probed.
  pub max_pause_ms: u64,
  /// Abort bound: maximum parks per quota episode (a successful model call
  /// while parked resets the episode). Default 8, the same anchor as the
  /// TS `maxParks`.
  pub max_parks: u32,
}

/// Default policy (TS `DEFAULT_PROVIDER_WAIT_POLICY`'s park keys): park on,
/// 24h per park, 8 parks per episode.
pub const DEFAULT_PROVIDER_PARK_POLICY: ProviderParkPolicy = ProviderParkPolicy {
  pause_until_reset: true,
  max_pause_ms: 86_400_000,
  max_parks: 8,
};

/// Why no park happened (TS `ProviderParkDecision`'s `none` reasons).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoParkReason {
  /// `pauseUntilReset: false`: the pre-park immediate abort.
  Disabled,
  /// The episode's park budget is spent: abort exactly like the bounded
  /// wait the park replaced.
  ParkBudget,
  /// No provider-reported reset: the bounded wait keeps its abort behavior
  /// (a blind park would guess a wake time).
  NoReset,
  /// The run's deadline has passed: a park would wait past it.
  Deadline,
}

/// What ends a park: the provider's reset, or a bound that comes before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParkEnd {
  /// The provider-reported reset plus [`PROVIDER_RESUME_GRACE_MS`].
  Reset,
  /// The per-park ceiling (`retry.provider.waitForUsage.maxPauseMs`,
  /// clamped to [`MAX_PROVIDER_PAUSE_MS`]): the session wakes, retries,
  /// and parks again while the limit holds.
  MaxPause,
  /// The run's deadline (its time budget).
  Deadline,
}

/// Resolution of one park decision (TS `ProviderParkDecision`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderParkDecision {
  /// Park, then wake `resume_after_ms` from now, at the `end` that comes
  /// first.
  Park { resume_after_ms: u64, end: ParkEnd },
  /// No park; the give-up it would have replaced stands.
  None { reason: NoParkReason },
}

/// Park decision after a quota failure whose provider-reported reset exceeds
/// the bounded wait (TS `providerParkDecision`): pure and clock-free — the
/// caller owns the clock at the seam. `time_left_ms` is what is left until
/// the run's deadline (`None`: the run has no time limit): a park ends by
/// the deadline, and none starts once it passed.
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
  // The earliest end wins; on a tie the reset, then the ceiling.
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

/// A span as the park sentences read it: its two largest units from the
/// first nonzero one (`5 d 5 h`, `1 d`, `2 h 30 min`, `45 s`); `<n> ms`
/// below a second.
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

/// One park as its status text reports it: the provider's wait, the
/// bounded wait it exceeded, the park applied, and what wakes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParkedWait {
  /// The provider-reported wait (ms).
  pub reset_ms: u64,
  /// `retry.provider.maxRetryDelayMs`: the bounded wait it exceeded.
  pub retry_cap_ms: u64,
  /// The park applied (ms from the failure to the wake).
  pub park_ms: u64,
  /// What ends the park.
  pub end: ParkEnd,
  /// Wall-clock wake time (epoch ms).
  pub resume_at_ms: u64,
  /// What wakes the session at the park's end.
  pub wake: ParkWake,
}

/// What wakes a parked session: the embedding's scheduler, or nothing in
/// this process (a headless run hosts no scheduler).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParkWake {
  /// The scheduler fires the wake job at the park's end.
  Scheduled,
  /// No scheduler: the saved session (this id) continues on a later
  /// `eukhe --resume <id>`.
  Resume(String),
  /// No scheduler and no saved session: nothing continues it.
  Unsaved,
}

/// The `provider_stream_failure` diagnostic of a failed assistant message,
/// when it carries one.
fn stream_failure_diagnostic(message: &AssistantMessage) -> Option<&AssistantMessageDiagnostic> {
  message
    .diagnostics
    .as_ref()?
    .iter()
    .find(|diagnostic| diagnostic.kind.as_str() == "provider_stream_failure")
}

/// Whether a failed assistant message is quota-classified (the TS wait class
/// `usage`: 429 / usage-limit rejections): the `provider_stream_failure`
/// diagnostic's `rate_limit` kind.
#[must_use]
pub fn is_quota_block_failure(message: &AssistantMessage) -> bool {
  stream_failure_diagnostic(message)
    .and_then(|diagnostic| diagnostic.details.as_ref())
    .and_then(|details| details.get("kind"))
    .and_then(serde_json::Value::as_str)
    == Some("rate_limit")
}

/// The provider-reported reset of a quota failure, in milliseconds
/// (`retryAfterMs` on the stream-failure diagnostic — the codex usage-limit
/// parse and the `Retry-After` header both land there).
#[must_use]
pub fn quota_failure_reset_ms(message: &AssistantMessage) -> Option<u64> {
  let diagnostic = stream_failure_diagnostic(message)?;
  let details = diagnostic.details.as_ref()?;
  details
    .get("retryAfterMs")
    .and_then(serde_json::Value::as_u64)
}

fn iso_ms(resume_at_ms: u64) -> String {
  crate::session::manager::format_iso(i64::try_from(resume_at_ms).unwrap_or(i64::MAX))
}

/// Why a park ends when it does, for the parked sentence.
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

/// How the parked session continues, for the parked sentence.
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

/// The parked status text surfaced as the chain's final error (TS
/// `_parkForQuotaReset`: `"<abort>. Session parked until <time> and will
/// resume automatically (…): <error>"`): the provider's wait, the park
/// applied, why it ends then, and what wakes it.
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

/// The already-parked status of a live park this failure re-hit (the old
/// engine's already-parked arm): the turn ends without a retry.
#[must_use]
pub fn quota_already_parked_final_error(resume_at_ms: u64, error: &str) -> String {
  format!(
        "Session is parked until {} waiting for the provider usage reset; this turn ended without a retry: {error}",
        iso_ms(resume_at_ms)
    )
}

/// The park state of one conversation: the durable `eukhe.quota_park`
/// document (the quota park state, persisted). A
/// fork starts unparked.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParkDocState {
  /// Wall-clock wake time of the park (epoch ms).
  pub resume_at_ms: u64,
  /// Parks consumed in the episode when it parked.
  pub park_count: u32,
  /// Id of the durable one-shot wake job.
  pub job_id: Option<String>,
  /// The provider whose quota blocked the episode.
  pub provider: Option<String>,
  /// Wake re-arms spent by a park whose wake fired without resuming and
  /// without a reported reset (TS `_recoverQuotaParkWake`).
  pub wake_retries: u32,
}

/// The durable quota-park document of the root conversation. The default
/// state is "no park"; the runtime clears a park by resetting the document
/// to the default.
pub static PARK_DOC: ConversationDoc<ParkDocState> =
  v1_doc("eukhe.quota_park", LatestFork::Initial, Checkpoint::Never);

/// The transcript row data of one park transition (the old
/// `provider_quota_park` entry's payload, same keys).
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

/// The transcript row data of one resume (or drop) transition (the old
/// `provider_quota_resume` entry's payload, same keys).
#[must_use]
pub fn resume_entry_data(outcome: &str) -> serde_json::Value {
  serde_json::json!({ "outcome": outcome })
}

#[cfg(test)]
#[path = "park_tests.rs"]
mod tests;
