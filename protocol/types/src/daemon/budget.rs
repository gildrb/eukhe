use serde::{Deserialize, Serialize};

use crate::budget::{BudgetAmounts, BudgetReport};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetReply {
  pub budget: Option<BudgetReport>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetLimitsReply {
  pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetAuditReply {
  pub audit: BudgetAudit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetAudit {
  pub records: u64,
  pub settled: BudgetAmounts,
  pub spent: BudgetAmounts,
  pub exact: bool,
  pub first_mismatch: Option<u64>,
}

#[cfg(test)]
#[path = "budget_tests.rs"]
mod tests;
