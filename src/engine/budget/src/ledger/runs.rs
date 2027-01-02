use eukhe_bend::rules::limits::{self as limits_core, renew};
use eukhe_types::budget::{
  BudgetAmounts, BudgetDimension, BudgetLimits, BudgetPhase, BudgetReport, LimitSource, LimitValue,
  NextRun, PlanShare, RunLimits, BUDGET_AMOUNT_MAX,
};

use super::{
  resume, standing, step::checked_amounts, Ledger, LedgerError, Locked, OpenMode, Standing,
};
use crate::amounts::{add, balance, deadline_ms, mask, to_ask, unlimited};
use crate::record::{Account, Op, RunRecord, State};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
  Now,
  Kept,
}

fn lims(limits: &BudgetLimits) -> RunLimits {
  let val = |limit: Option<u64>| Some(limit.map_or(LimitValue::Unlimited, LimitValue::At));
  RunLimits {
    cost_micros: val(limits.cost_micros),
    tokens: val(limits.tokens),
    time_ms: val(limits.time_ms),
    tool_calls: val(limits.tool_calls),
    requests: val(limits.requests),
  }
}

/// # Errors
pub fn floor(
  limits: &BudgetLimits,
  first: BudgetAmounts,
  keep: BudgetAmounts,
) -> Result<Option<BudgetDimension>, eukhe_bend::Error> {
  limits_core::floor(&lims(limits), to_ask(first), to_ask(keep))
}

pub(super) fn renewed(
  mut state: State,
  limits: &BudgetLimits,
  run: &RunRecord,
  now_ms: u64,
  mark: BudgetAmounts,
  program_runs: u64,
) -> Result<State, LedgerError> {
  let until = limits
    .time_ms
    .map_or(BUDGET_AMOUNT_MAX, |ms| now_ms.saturating_add(ms));
  checked_amounts(limits, until)?;
  let total = add(state.account.spent, state.tally);
  state.account.free = mask(state.account.free, limits);
  state.account.spent = mask(total, limits);
  state.account.over = mask(state.account.over, limits);
  state.account.until = BUDGET_AMOUNT_MAX;
  let acct = renew(
    &lims(limits),
    balance(mask(mark, limits)),
    now_ms,
    &state.account.to_acct(),
  )?;
  let members = resume(state.members);
  let account = Account::from_acct(&acct, state.account.holds, None)?;
  Ok(State {
    account,
    limits: *limits,
    members,
    run: Some(run.clone()),
    tally: unlimited(total, limits),
    mark,
    program_runs,
    plan: None,
    ..state
  })
}

pub(super) fn set_where_limited(
  run: Option<RunRecord>,
  before: &BudgetLimits,
  after: &BudgetLimits,
) -> Option<RunRecord> {
  run.map(|run| RunRecord {
    sources: super::step::new_limits(before, after).fold(run.sources, |sources, (dimension, _)| {
      sources.with(dimension, LimitSource::Set)
    }),
    ..run
  })
}

pub(super) fn plan_wrapped(
  mut state: State,
  agent: &str,
  plan: &PlanShare,
) -> Result<State, LedgerError> {
  let Some(member) = state.members.get_mut(agent) else {
    return Err(::core::convert::Into::into(LedgerError::NotMember(
      agent.to_owned(),
    )));
  };
  if member.phase == BudgetPhase::Working {
    member.phase = BudgetPhase::WrapUp;
    member.short = None;
  }
  state.plan = Some(plan.clone());
  Ok(state)
}

fn renew_op(
  state: Option<&State>,
  session_id: &str,
  limits: BudgetLimits,
  run: RunRecord,
  mark: Mark,
  now: u64,
) -> Op {
  let Some(state) = state else {
    return Op::Open {
      agent: session_id.to_owned(),
      limits,
      deadline_ms: deadline_ms(&limits, now),
      parent: None,
      run: Some(run),
    };
  };
  let (mark, program_runs, next_run) = match mark {
    Mark::Now => (add(state.account.spent, state.tally), 0, NextRun::default()),
    Mark::Kept => (state.mark, state.program_runs, state.next_run.clone()),
  };
  Op::Renew {
    limits,
    run,
    now_ms: now,
    mark,
    program_runs,
    next_run,
  }
}

impl Ledger {
  /// # Errors
  pub fn start_run(
    &self,
    limits: BudgetLimits,
    run: RunRecord,
  ) -> Result<BudgetReport, LedgerError> {
    self.renew(limits, run, Mark::Now)
  }

  /// # Errors
  pub fn set_run(&self, limits: BudgetLimits, run: RunRecord) -> Result<BudgetReport, LedgerError> {
    self.renew(limits, run, Mark::Kept)
  }

  fn renew(
    &self,
    limits: BudgetLimits,
    run: RunRecord,
    mark: Mark,
  ) -> Result<BudgetReport, LedgerError> {
    self.update_run(|state, now| {
      (
        None,
        renew_op(state, &self.session_id, limits, run, mark, now),
      )
    })
  }

  fn update_run(
    &self,
    change: impl FnOnce(Option<&State>, u64) -> (Option<Op>, Op),
  ) -> Result<BudgetReport, LedgerError> {
    if self.link_path().is_file() {
      return Err(LedgerError::NotRoot(self.session_id.clone()));
    }
    let locked = self.create_account()?;
    let now = (self.clock)();
    let state = locked.state();
    if state.is_some_and(|state| !matches!(standing(state), Standing::Root)) {
      return Err(LedgerError::NotRoot(self.session_id.clone()));
    }
    let (open, op) = change(state, now);
    let locked = locked.apply_all(open.into_iter().chain([op]), now)?;
    Ok(locked.report(&self.session_id, &self.session_id, now))
  }

  /// # Errors
  pub fn run(&self) -> Result<Option<RunRecord>, LedgerError> {
    Ok(
      Locked::open(&self.path(), OpenMode::Existing, self.lease()?)?
        .and_then(|locked| locked.state().and_then(|state| state.run.clone())),
    )
  }

  /// # Errors
  pub fn next_run(&self) -> Result<NextRun, LedgerError> {
    Ok(
      Locked::open(&self.path(), OpenMode::Existing, self.lease()?)?
        .and_then(|locked| locked.state().map(|state| state.next_run.clone()))
        .unwrap_or_default(),
    )
  }

  /// # Errors
  pub fn awaits_run(&self) -> Result<bool, LedgerError> {
    if self.link_path().is_file() {
      return Ok(false);
    }
    Ok(
      Locked::open(&self.path(), OpenMode::Existing, self.lease()?)?
        .and_then(|locked| {
          locked
            .state()
            .map(|state| state.run.is_none() && matches!(standing(state), Standing::Root))
        })
        .unwrap_or(true),
    )
  }

  /// # Errors
  pub fn change_next_run(
    &self,
    change: impl FnOnce(&NextRun) -> NextRun,
  ) -> Result<BudgetReport, LedgerError> {
    self.update_run(|state, _| {
      let (open, next_run) = if let Some(state) = state {
        (None, change(&state.next_run))
      } else {
        let open = Op::Open {
          agent: self.session_id.clone(),
          limits: BudgetLimits::default(),
          deadline_ms: None,
          parent: None,
          run: None,
        };
        (Some(open), change(&NextRun::default()))
      };
      (open, Op::NextRun { next_run })
    })
  }

  /// # Errors
  pub fn plan_wrap(&self, agent: &str, plan: PlanShare) -> Result<BudgetReport, LedgerError> {
    self.update(agent, |_, _| {
      Some(Op::PlanWrap {
        agent: agent.to_owned(),
        plan,
      })
    })
  }
}
