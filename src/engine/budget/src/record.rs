use std::collections::BTreeMap;

use eukhe_bend::rules::budget::{Acct, Hold};
use eukhe_types::budget::{
  BudgetAmounts, BudgetDimension, BudgetLimits, BudgetPhase, BudgetSources, NextRun, PlanShare,
  RunKind, RunLimits,
};
pub use eukhe_types::budget::{BudgetRefusal as RefusalRecord, BudgetUse as UseRecord};
use serde::{Deserialize, Serialize};

use crate::amounts::{add, balance, from_amt, to_amt};

pub const PROGRAM_LABEL: &str = "program:";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoldRecord {
  pub id: u64,
  pub agent: String,
  pub amount: BudgetAmounts,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub key: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Account {
  pub free: BudgetAmounts,
  pub spent: BudgetAmounts,
  pub lent: BudgetAmounts,
  pub over: BudgetAmounts,
  pub holds: Vec<HoldRecord>,
  pub until: u64,
}

impl Account {
  pub(crate) fn to_acct(&self) -> Acct {
    Acct {
      free: balance(self.free),
      spent: balance(self.spent),
      lent: balance(self.lent),
      over: balance(self.over),
      holds: self
        .holds
        .iter()
        .map(|hold| Hold {
          id: hold.id,
          amt: balance(hold.amount),
        })
        .collect(),
      until: self.until,
    }
  }

  pub(crate) fn from_acct(
    acct: &Acct,
    before: Vec<HoldRecord>,
    granted: Option<HoldRecord>,
  ) -> Result<Account, super::LedgerError> {
    let mut known = BTreeMap::new();
    for hold in before.into_iter().chain(granted) {
      let id = hold.id;
      if known.insert(id, hold).is_some() {
        return Err(super::LedgerError::DuplicateHold(id));
      }
    }
    let mut holds = Vec::with_capacity(acct.holds.len());
    for hold in &acct.holds {
      let record = known
        .remove(&hold.id)
        .ok_or(super::LedgerError::MissingHold(hold.id))?;
      let amount = from_amt(hold.amt);
      if hold.amt != to_amt(record.amount) {
        return Err(super::LedgerError::HoldMismatch(hold.id));
      }
      holds.push(HoldRecord {
        id: hold.id,
        agent: record.agent,
        amount,
        key: record.key,
      });
    }
    Ok(Account {
      free: from_amt(acct.free),
      spent: from_amt(acct.spent),
      lent: from_amt(acct.lent),
      over: from_amt(acct.over),
      holds,
      until: acct.until,
    })
  }

  pub(crate) fn held(&self) -> BudgetAmounts {
    self
      .holds
      .iter()
      .fold(BudgetAmounts::default(), |sum, hold| add(sum, hold.amount))
  }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Member {
  #[serde(skip_serializing_if = "Option::is_none")]
  pub parent: Option<String>,
  pub keep: BudgetAmounts,
  pub phase: BudgetPhase,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub short: Option<BudgetDimension>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParentRef {
  pub session_id: String,
  pub carve: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildCarve {
  pub carve: u64,
  pub agent: String,
  pub limits: BudgetLimits,
  pub until: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RunRecord {
  pub kind: RunKind,
  pub sources: BudgetSources,
  #[serde(skip_serializing_if = "RunLimits::is_unset")]
  pub standing: RunLimits,
  #[serde(skip_serializing_if = "RunLimits::is_unset")]
  pub asked: RunLimits,
  #[serde(skip_serializing_if = "Vec::is_empty")]
  pub presets: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  rename_all = "snake_case",
  tag = "kind",
  rename_all_fields = "camelCase"
)]
pub enum Op {
  Open {
    agent: String,
    limits: BudgetLimits,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deadline_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parent: Option<ParentRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    run: Option<RunRecord>,
  },
  Renew {
    limits: BudgetLimits,
    run: RunRecord,
    now_ms: u64,
    #[serde(default, skip_serializing_if = "BudgetAmounts::is_zero")]
    mark: BudgetAmounts,
    #[serde(default, skip_serializing_if = "is_zero")]
    program_runs: u64,
    #[serde(default, skip_serializing_if = "NextRun::is_empty")]
    next_run: NextRun,
  },
  NextRun {
    next_run: NextRun,
  },
  PlanWrap {
    agent: String,
    plan: PlanShare,
  },
  Join {
    agent: String,
    parent: String,
  },
  Reserve {
    id: u64,
    agent: String,
    #[serde(rename = "use")]
    use_: UseRecord,
    label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    now_ms: u64,
    keep: BudgetAmounts,
    #[serde(default)]
    step: BudgetAmounts,
    #[serde(default)]
    share: u64,
    offers: Vec<BudgetAmounts>,
  },
  Settle {
    id: u64,
    actual: BudgetAmounts,
  },
  Lose {
    id: u64,
  },
  Recover {
    agent: String,
  },
  Release {
    agent: String,
  },
  Carve {
    agent: String,
    child: String,
    carve: u64,
    limits: BudgetLimits,
    now_ms: u64,
  },
  Return {
    carve: u64,
    account: Account,
  },
  Reclaim {
    child: String,
    carve: u64,
    account: Account,
  },
  Fund {
    amount: BudgetAmounts,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parent: Option<ParentRef>,
    now_ms: u64,
  },
  Limit {
    limits: BudgetLimits,
    now_ms: u64,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  rename_all = "snake_case",
  tag = "kind",
  rename_all_fields = "camelCase"
)]
pub enum Outcome {
  Done,
  Granted {
    index: usize,
    amount: BudgetAmounts,
    #[serde(default)]
    low: bool,
  },
  Refused {
    refusal: RefusalRecord,
  },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct State {
  pub account: Account,
  pub limits: BudgetLimits,
  pub next_id: u64,
  pub next_carve: u64,
  pub members: BTreeMap<String, Member>,
  #[serde(skip_serializing_if = "BTreeMap::is_empty")]
  pub children: BTreeMap<String, ChildCarve>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub parent: Option<ParentRef>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub returned: Option<Account>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub run: Option<RunRecord>,
  #[serde(skip_serializing_if = "BudgetAmounts::is_zero")]
  pub tally: BudgetAmounts,
  #[serde(skip_serializing_if = "BudgetAmounts::is_zero")]
  pub mark: BudgetAmounts,
  #[serde(skip_serializing_if = "BTreeMap::is_empty")]
  pub lost: BTreeMap<String, u64>,
  #[serde(skip_serializing_if = "is_zero")]
  pub program_runs: u64,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub plan: Option<PlanShare>,
  #[serde(skip_serializing_if = "NextRun::is_empty")]
  pub next_run: NextRun,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
  pub seq: u64,
  pub at_ms: u64,
  pub op: Op,
  pub outcome: Outcome,
  pub state: State,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's `skip_serializing_if` passes a reference.
fn is_zero(count: &u64) -> bool {
  *count == 0
}
