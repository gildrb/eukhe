use anyhow::{Context, Result};
use eukhe_types::budget::{BudgetAmounts, BudgetReport, RunLimits};
use eukhe_types::daemon::{
  BudgetAudit, BudgetAuditReply, BudgetLimitsReply, BudgetReply, DaemonCommand,
};
use serde_json::Map;

use super::DaemonClient;

impl DaemonClient {
  /// # Errors
  pub async fn get_budget(&self, active_session_id: &str) -> Result<Option<BudgetReport>> {
    let reply: BudgetReply = self
      .request_typed(DaemonCommand::GetBudget {
        id: None,
        active_session_id: active_session_id.to_string(),
        rest: Map::default(),
      })
      .await?;
    Ok(reply.budget)
  }

  /// # Errors
  pub async fn set_budget(
    &self,
    active_session_id: &str,
    limits: RunLimits,
  ) -> Result<BudgetReport> {
    let reply = self
      .request_typed(DaemonCommand::SetBudget {
        id: None,
        active_session_id: active_session_id.to_string(),
        limits,
        standing: false,
        rest: Map::default(),
      })
      .await?;
    changed_budget("set_budget", reply)
  }

  /// # Errors
  pub async fn set_budget_limits(&self, active_session_id: &str, on: bool) -> Result<String> {
    let reply: BudgetLimitsReply = self
      .request_typed(DaemonCommand::SetBudgetLimits {
        id: None,
        active_session_id: active_session_id.to_string(),
        on,
        rest: Map::default(),
      })
      .await?;
    Ok(reply.text)
  }

  /// # Errors
  pub async fn add_budget(
    &self,
    active_session_id: &str,
    amounts: BudgetAmounts,
  ) -> Result<BudgetReport> {
    let reply = self
      .request_typed(DaemonCommand::AddBudget {
        id: None,
        active_session_id: active_session_id.to_string(),
        amounts,
        rest: Map::default(),
      })
      .await?;
    changed_budget("add_budget", reply)
  }

  /// # Errors
  pub async fn audit_budget(&self, active_session_id: &str) -> Result<BudgetAudit> {
    let reply: BudgetAuditReply = self
      .request_typed(DaemonCommand::AuditBudget {
        id: None,
        active_session_id: active_session_id.to_string(),
        rest: Map::default(),
      })
      .await?;
    Ok(reply.audit)
  }
}

fn changed_budget(command: &str, reply: BudgetReply) -> Result<BudgetReport> {
  reply
    .budget
    .with_context(|| format!("the daemon answered {command} without a budget"))
}

#[cfg(test)]
#[path = "budget_tests.rs"]
mod tests;
