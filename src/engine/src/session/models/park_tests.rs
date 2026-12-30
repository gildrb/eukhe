use super::*;
use eukhe_types::pi_ai::{Api, DiagnosticKind, JsonObject, ProviderId, StopReason, Usage};

/// A failed assistant message with one `provider_stream_failure`
/// diagnostic whose `details` are the recorded payload.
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
fn entry_data_keeps_the_old_row_keys() {
  let resume_at = 1_768_000_000_000_u64;
  let iso = crate::storage::history::manager::format_iso(i64::try_from(resume_at).unwrap());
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

/// A park ends by the run's deadline: it wakes no later than the time
/// left, and none starts once the deadline passed.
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
