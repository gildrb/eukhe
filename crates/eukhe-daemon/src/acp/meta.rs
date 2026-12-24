use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const EUKHE_META_NAMESPACE: &str = "com.eukhe";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EukheCwdMeta {
  pub requested: String,
  pub actual: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EukheQuiescenceMeta {
  pub outstanding_subagents: u64,
  pub remaining_autonomous_continuations: u64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub waiting_on: Option<eukhe_types::daemon::WaitingOn>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EukheEventPhase {
  #[serde(rename = "event")]
  Event,
  #[serde(rename = "responseBoundary")]
  ResponseBoundary,
  #[serde(rename = "terminalQuiescence")]
  TerminalQuiescence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EukheOutcome {
  #[serde(rename = "result")]
  Result,
  #[serde(rename = "error")]
  Error,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EukheSessionMeta {
  #[serde(skip_serializing_if = "Option::is_none")]
  pub prompt_turn_id: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub event_sequence: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub phase: Option<EukheEventPhase>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub outcome: Option<EukheOutcome>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub terminal_quiescence_expected: Option<bool>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub cwd: Option<EukheCwdMeta>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub quiescence: Option<EukheQuiescenceMeta>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub python: Option<Value>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub heartbeats_changed: Option<bool>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub r#loop: Option<eukhe_types::loop_mode::LoopStatus>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub budget: Option<eukhe_types::budget::BudgetReport>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub refinement: Option<EukheRefinementMeta>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub agent_message: Option<EukheAgentMessageMeta>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub compaction: Option<EukheCompactionMeta>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub subagents: Option<Vec<EukheSubagentMeta>>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub autonomous: Option<EukheAutonomousMeta>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EukheRefinementMeta {
  pub status: String,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub summary: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub changes: Option<Vec<String>>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EukheAgentMessageMeta {
  pub tool_call_id: String,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub target: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub delivery_status: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EukheCompactionMeta {
  #[serde(skip_serializing_if = "Option::is_none")]
  pub tokens_before: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EukheSubagentMeta {
  pub id: String,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub session_name: Option<String>,
  pub status: String,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub model: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub depth: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub token_count: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EukheAutonomousMeta {
  pub enabled: bool,
  pub continuations_used: u64,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub limit_reason: Option<String>,
}

pub fn autonomous_meta(
  status: &eukhe_core::autonomous::AgentAutonomousStatus,
) -> EukheAutonomousMeta {
  EukheAutonomousMeta {
    enabled: status.enabled,
    continuations_used: status.continuations_used,
    limit_reason: status
      .last_stop
      .map(|stop| stop.describe(status.budget.as_ref())),
  }
}

pub fn acp_stop_reason_for_status(
  cancelled: bool,
  status: Option<&eukhe_core::autonomous::AgentAutonomousStatus>,
  assistant_stop_reason: Option<eukhe_types::ai::StopReason>,
) -> super::types::AcpStopReason {
  use eukhe_core::autonomous::AutonomousStop;
  use eukhe_types::ai::StopReason;
  if cancelled {
    return super::types::AcpStopReason::Cancelled;
  }
  let budget = status.and_then(|status| status.budget.as_ref());
  match status
    .filter(|status| status.enabled)
    .and_then(|status| status.last_stop)
  {
    Some(AutonomousStop::Budget) => limit_stop_reason(budget.and_then(|report| report.short)),
    Some(AutonomousStop::Checks(_) | AutonomousStop::NoProgress { .. }) | None => {
      match assistant_stop_reason {
        Some(StopReason::Length) => super::types::AcpStopReason::MaxTokens,
        Some(StopReason::Error) => {
          budget_stop_reason(budget).unwrap_or(super::types::AcpStopReason::EndTurn)
        }
        Some(StopReason::Stop | StopReason::ToolUse | StopReason::Aborted) | None => {
          super::types::AcpStopReason::EndTurn
        }
      }
    }
  }
}

pub fn budget_stop_reason(
  budget: Option<&eukhe_types::budget::BudgetReport>,
) -> Option<super::types::AcpStopReason> {
  use eukhe_core::autonomous::SessionBudget;
  match SessionBudget::of(budget) {
    SessionBudget::Working => None,
    SessionBudget::Short(short) => Some(limit_stop_reason(short)),
  }
}

fn limit_stop_reason(
  short: Option<eukhe_types::budget::BudgetDimension>,
) -> super::types::AcpStopReason {
  use eukhe_types::budget::BudgetDimension;
  match short {
    Some(BudgetDimension::Tokens) => super::types::AcpStopReason::MaxTokens,
    Some(
      BudgetDimension::Cost
      | BudgetDimension::Time
      | BudgetDimension::ToolCalls
      | BudgetDimension::Requests,
    )
    | None => super::types::AcpStopReason::MaxTurnRequests,
  }
}

pub fn eukhe_meta(payload: &EukheSessionMeta) -> Value {
  json!({ EUKHE_META_NAMESPACE: payload })
}

#[cfg(test)]
mod tests {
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
    use eukhe_core::autonomous::{AgentAutonomousStatus, AutonomousStop};
    use eukhe_types::ai::StopReason;
    use eukhe_types::budget::{BudgetDimension, BudgetPhase, BudgetReport};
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
}
