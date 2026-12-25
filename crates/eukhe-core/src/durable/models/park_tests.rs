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

/// A 5 d 5 h provider wait parked for the 24 h ceiling: the text names
/// the provider's wait, the park, and the setting that ends it first.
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

/// A park no scheduler wakes (a headless run) says it stays parked and
/// how the session continues; never that it resumes on its own.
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
