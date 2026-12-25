use serde::{Deserialize, Serialize};

use crate::budget::{BudgetAmounts, BudgetReport};

/// The `get_budget`, `set_budget` and `add_budget` response data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetReply {
  /// The session's budget; `null` for a session without one.
  pub budget: Option<BudgetReport>,
}

/// The `set_budget_limits` response data: the line the toggle answers
/// with (`Limits on: ...`, `Limits off: ...`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetLimitsReply {
  pub text: String,
}

/// The `audit_budget` response data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetAuditReply {
  pub audit: BudgetAudit,
}

/// What an audit of a session's budget ledger found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetAudit {
  /// How many records the ledger holds.
  pub records: u64,
  /// The sum of every settled spend: settlements, recoveries, and the
  /// spends of the children that ended.
  pub settled: BudgetAmounts,
  /// What the ledger reports as spent.
  pub spent: BudgetAmounts,
  /// Every record replays from the one before it and the settled spends
  /// add up to the reported total.
  pub exact: bool,
  /// The first record the compiled core does not reproduce from the
  /// record before it; `null` when every record replays.
  pub first_mismatch: Option<u64>,
}

#[cfg(test)]
#[path = "budget_tests.rs"]
mod tests;
