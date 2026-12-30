use super::*;

#[test]
fn meta_wraps_under_the_namespace_key() {
  let wrapped = eukhe_meta(&EukheSessionMeta {
    prompt_turn_id: Some(1),
    event_sequence: Some(2),
    phase: Some(EukheEventPhase::ResponseBoundary),
    outcome: Some(EukheOutcome::Error),
    ..Default::default()
  });
  assert_eq!(
    wrapped,
    json!({ "com.eukhe": {
        "promptTurnId": 1,
        "eventSequence": 2,
        "phase": "responseBoundary",
        "outcome": "error",
    }})
  );
}

#[test]
fn acp_stop_reason_keeps_cancel_and_run_limits_first() {
  use super::super::types::AcpStopReason;
  use eukhe_core::orchestration::autonomous::config::{AgentAutonomousStatus, AutonomousStop};
  use eukhe_types::ai::StopReason;
  use eukhe_types::budget::{BudgetDimension, BudgetPhase, BudgetReport};
  // An enabled run whose session budget ran short in `short` (and
  // stopped it then).
  let status = |enabled: bool, short: Option<BudgetDimension>| AgentAutonomousStatus {
    enabled,
    continuations_used: 0,
    started_at: None,
    last_stop: short.map(|_| AutonomousStop::Budget),
    budget: Some(BudgetReport {
      phase: if short.is_some() {
        BudgetPhase::WrapUp
      } else {
        BudgetPhase::Working
      },
      short,
      ..BudgetReport::default()
    }),
  };
  let reason = |cancelled, status: AgentAutonomousStatus, stop| {
    acp_stop_reason_for_status(cancelled, Some(&status), Some(stop))
  };
  assert_eq!(
    [
      reason(true, status(false, None), StopReason::Length),
      reason(false, status(true, None), StopReason::Length),
      reason(
        false,
        status(true, Some(BudgetDimension::Requests)),
        StopReason::Length
      ),
      reason(
        false,
        status(true, Some(BudgetDimension::Tokens)),
        StopReason::Stop
      ),
    ],
    [
      AcpStopReason::Cancelled,
      AcpStopReason::MaxTokens,
      AcpStopReason::MaxTurnRequests,
      AcpStopReason::MaxTokens,
    ]
  );
}

#[test]
fn quiescence_serializes_camel_case() {
  let wrapped = eukhe_meta(&EukheSessionMeta {
    quiescence: Some(EukheQuiescenceMeta {
      outstanding_subagents: 0,
      remaining_autonomous_continuations: 0,
      waiting_on: None,
    }),
    ..Default::default()
  });
  assert_eq!(
    wrapped[EUKHE_META_NAMESPACE]["quiescence"],
    json!({ "outstandingSubagents": 0, "remainingAutonomousContinuations": 0 })
  );
}
