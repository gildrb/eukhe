mod runner;

pub(crate) use runner::run_gate_command;
pub use runner::{ChildProcessResult, GateCommandRunner, GitWorktreeSnapshot, ShellGateRunner};

use eukhe_types::acceptance::{AcceptanceLabel, CheckSpec};
use eukhe_types::budget::{BudgetDimension, BudgetPhase, BudgetReport, LimitValue, RunLimits};
use serde::{Deserialize, Serialize};

pub const DEFAULT_AUTONOMOUS_CONTINUATION_PROMPT: &str = "No human input is available in autonomous mode. Follow the user's latest directions. Answer outstanding questions directly and finish only the work still requested. Make and verify reasonable assumptions; report any step that needs the user. When done, give the final answer. The run's checks judge it and return a refuted claim with evidence.";

pub const UNLIMITED_AUTONOMOUS_LIMIT: u64 = 9_007_199_254_740_991;

pub const AUTONOMOUS_STATUS_CUSTOM_TYPE: &str = "autonomous_status";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AgentAutonomousConfig {
  pub enabled: Option<bool>,
  pub max_continuations: Option<u64>,
  pub max_turns: Option<u64>,
  pub max_tokens: Option<u64>,
  pub timeout_ms: Option<u64>,
  pub continuation_prompt: Option<String>,
  pub gates: Option<AgentAutonomousGateConfig>,
  pub subagent_keep_alive_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AgentAutonomousGateConfig {
  pub commands: Option<Vec<String>>,
  pub max_retries: Option<u64>,
  pub timeout_ms: Option<u64>,
}

fn limit_value(value: u64) -> LimitValue {
  if value >= UNLIMITED_AUTONOMOUS_LIMIT {
    LimitValue::Unlimited
  } else {
    LimitValue::At(value)
  }
}

impl AgentAutonomousConfig {
  #[must_use]
  pub fn limits(&self) -> RunLimits {
    RunLimits::default()
      .with(BudgetDimension::Requests, self.max_turns.map(limit_value))
      .with(BudgetDimension::Tokens, self.max_tokens.map(limit_value))
      .with(BudgetDimension::Time, self.timeout_ms.map(limit_value))
  }

  #[must_use]
  pub fn gate_checks(&self) -> Vec<CheckSpec> {
    let Some(gates) = &self.gates else {
      return Vec::new();
    };
    gates
      .commands
      .iter()
      .flatten()
      .map(|command| CheckSpec::Command {
        command: command.clone(),
        expect: 0,
        timeout_ms: gates.timeout_ms,
        protect: Vec::new(),
        strength: None,
      })
      .collect()
  }

  #[must_use]
  pub fn max_returns(&self) -> Option<u64> {
    self
      .gates
      .as_ref()
      .and_then(|gates| gates.max_retries)
      .or(self.max_continuations)
  }

  #[must_use]
  pub fn deprecation_note(&self) -> Option<String> {
    let mut moved = Vec::new();
    if self.max_turns.is_some() || self.max_tokens.is_some() || self.timeout_ms.is_some() {
      moved.push("its limits are the run's budget (/budget)");
    }
    if self.gates.is_some() || self.max_continuations.is_some() {
      moved.push("its gates and continuations are acceptance checks (/accept)");
    }
    if self.subagent_keep_alive_ms.is_some() {
      moved.push("the subagent keep-alive is removed");
    }
    (!moved.is_empty()).then(|| format!("Autonomous options are deprecated: {}.", moved.join("; ")))
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AutonomousStop {
  Checks(AcceptanceLabel),
  Budget,
  #[serde(rename_all = "camelCase")]
  NoProgress {
    stalls: u64,
  },
}

impl AutonomousStop {
  #[must_use]
  pub fn describe(self, budget: Option<&BudgetReport>) -> String {
    match self {
      Self::Checks(label) => format!("the checks ended the claim: {}", label.as_str()),
      Self::Budget => format!(
        "the run's {} budget is used up",
        budget
          .and_then(|report| report.short)
          .map_or("work", BudgetDimension::label)
      ),
      Self::NoProgress { stalls } => no_progress_reason(stalls),
    }
  }
}

#[must_use]
pub fn no_progress_reason(stalls: u64) -> String {
  format!(
        "no progress: {stalls} autonomous continuations in a row made no tool call with a new result, also after the harness asked for another approach"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionBudget {
  Working,
  Short(Option<BudgetDimension>),
}

impl SessionBudget {
  #[must_use]
  pub fn of(report: Option<&BudgetReport>) -> Self {
    if let Some(report) = report {
      match report.phase {
        BudgetPhase::Working => Self::Working,
        BudgetPhase::WrapUp | BudgetPhase::Exhausted => Self::Short(report.short),
      }
    } else {
      Self::Working
    }
  }

  #[must_use]
  pub fn rule(self) -> eukhe_bend::rules::autonomous::Budget {
    match self {
      Self::Working => eukhe_bend::rules::autonomous::Budget::Working,
      Self::Short(_) => eukhe_bend::rules::autonomous::Budget::Short,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentAutonomousStatus {
  pub enabled: bool,
  pub continuations_used: u64,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub started_at: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub last_stop: Option<AutonomousStop>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub budget: Option<BudgetReport>,
}

#[must_use]
pub fn autonomous_continuation_text(prompt: &str) -> String {
  format!("[autonomous-continuation]\n\n{prompt}")
}

#[must_use]
pub fn now_millis() -> u64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or_default(|duration| duration.as_millis() as u64)
}

#[cfg(test)]
#[path = "autonomous_tests.rs"]
mod tests;
