use anyhow::{Context, Result};
use eukhe_types::budget::{BudgetAmounts, BudgetReport, RunLimits};
use eukhe_types::daemon::{
  BudgetAudit, BudgetAuditReply, BudgetLimitsReply, BudgetReply, DaemonCommand,
};
use serde_json::Map;

use super::DaemonClient;

impl DaemonClient {
  /// The budget of the session `active_session_id`; `None` when the
  /// session has no budget.
  ///
  /// # Errors
  ///
  /// The request fails, the daemon refuses it
  /// ([`RequestRejected`](super::RequestRejected)), or its answer has
  /// another shape.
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

  /// Set the limits of the running run of the session
  /// `active_session_id`, or, while it runs nothing, of its next run (a
  /// number or `unlimited` per dimension); answers the new budget.
  ///
  /// # Errors
  ///
  /// The request fails, the daemon refuses it
  /// ([`RequestRejected`](super::RequestRejected), with the ledger's
  /// message), or its answer has another shape.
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

  /// Turn the principal's limits (`budget.limits`) on or off through the
  /// session `active_session_id`'s daemon; answers the line that says
  /// what they enforce.
  ///
  /// # Errors
  ///
  /// The request fails, the daemon refuses it
  /// ([`RequestRejected`](super::RequestRejected)), or its answer has
  /// another shape.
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

  /// Add `amounts` to the budget of the session `active_session_id`, so
  /// a session that used its budget up works again; a session without a
  /// budget gets `amounts` as its budget. Answers the new budget.
  ///
  /// # Errors
  ///
  /// The request fails, the daemon refuses it
  /// ([`RequestRejected`](super::RequestRejected), with the ledger's
  /// message), or its answer has another shape.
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

  /// Audit the budget ledger of the session `active_session_id`: every
  /// record replayed, and the settled spends against the reported total.
  ///
  /// # Errors
  ///
  /// The request fails, the daemon refuses it
  /// ([`RequestRejected`](super::RequestRejected): the session has no
  /// budget, or its ledger does not read), or its answer has another
  /// shape.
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

/// The budget a `set_budget` or `add_budget` answer carries.
fn changed_budget(command: &str, reply: BudgetReply) -> Result<BudgetReport> {
  reply
    .budget
    .with_context(|| format!("the daemon answered {command} without a budget"))
}

#[cfg(test)]
#[path = "budget_tests.rs"]
mod tests;
