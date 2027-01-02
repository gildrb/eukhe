use super::runs;
use super::{
  add, core, deadline_ms, from_ask, limits_amounts, mask, to_amt, to_ask, unlimited, LedgerError,
  Use, BUDGET_AMOUNT_MAX,
};
use crate::record::{
  Account, ChildCarve, HoldRecord, Member, Op, Outcome, RunRecord, State, PROGRAM_LABEL,
};
use eukhe_bend::rules::budget_owner;
use eukhe_types::budget::{BudgetAmounts, BudgetDimension, BudgetLimits, BudgetPhase};
use std::collections::BTreeMap;

pub(super) fn raise(
  limits: BudgetLimits,
  amount: BudgetAmounts,
) -> Result<BudgetLimits, LedgerError> {
  BudgetDimension::ALL
    .into_iter()
    .try_fold(limits, |limits, dimension| {
      let more = amount.get(dimension);
      if more == 0 {
        return Ok(limits);
      }
      let total = limits.get(dimension).unwrap_or(0).saturating_add(more);
      if total > BUDGET_AMOUNT_MAX {
        return Err(LedgerError::TooLarge);
      }
      Ok(limits.with(dimension, Some(total)))
    })
}

pub(super) fn above(state: &State, agent: &str) -> BudgetAmounts {
  let first = state
    .members
    .get(agent)
    .and_then(|member| member.parent.as_deref());
  std::iter::successors(first.and_then(|id| state.members.get(id)), |member| {
    member
      .parent
      .as_deref()
      .and_then(|id| state.members.get(id))
  })
  .take(state.members.len())
  .fold(BudgetAmounts::default(), |sum, member| {
    add(sum, member.keep)
  })
}

pub(super) fn time_left(state: &State, agent: &str, own: u64, now: u64) -> u64 {
  state
    .account
    .until
    .saturating_sub(now)
    .saturating_sub(above(state, agent).time_ms)
    .saturating_sub(own)
}

pub(super) fn clip_offers(
  state: &State,
  agent: &str,
  use_: Use,
  keep: BudgetAmounts,
  offers: &[BudgetAmounts],
  min_ms: u64,
  now: u64,
) -> Vec<BudgetAmounts> {
  match state.limits.time_ms {
    Some(_) => {
      let own = match use_ {
        Use::Work | Use::Side => keep.time_ms,
        Use::Final => 0,
      };
      let left = time_left(state, agent, own, now);
      offers
        .iter()
        .map(|offer| BudgetAmounts {
          time_ms: offer.time_ms.min(left.max(min_ms)),
          ..*offer
        })
        .collect()
    }
    None => offers.to_vec(),
  }
}

pub(super) fn side_keep(
  state: &State,
  agent: &str,
  use_: Use,
  keep: BudgetAmounts,
) -> BudgetAmounts {
  match use_ {
    Use::Side => state
      .members
      .get(agent)
      .map_or(keep, |member| BudgetAmounts {
        cost_micros: keep.cost_micros.max(member.keep.cost_micros),
        tokens: keep.tokens.max(member.keep.tokens),
        time_ms: keep.time_ms.max(member.keep.time_ms),
        tool_calls: keep.tool_calls.max(member.keep.tool_calls),
        requests: keep.requests.max(member.keep.requests),
      }),
    Use::Work | Use::Final => keep,
  }
}

pub(super) fn sharing(state: &State, agent: &str) -> u64 {
  let waiting = state
    .members
    .iter()
    .filter(|(member, at)| {
      member.as_str() != agent
        && at.phase == BudgetPhase::Working
        && !state
          .account
          .holds
          .iter()
          .any(|hold| &hold.agent == *member)
    })
    .count();
  u64::try_from(waiting).map_or(u64::MAX, |others| others.saturating_add(1))
}

fn add_lost(lost: &mut BTreeMap<String, u64>, key: &str, amount: u64) {
  lost
    .entry(key.to_owned())
    .and_modify(|held| *held = held.saturating_add(amount))
    .or_insert(amount);
}

fn settle_held(
  account: Account,
  agent: &str,
) -> Result<(Account, BTreeMap<String, u64>), LedgerError> {
  let mut lost = BTreeMap::new();
  for hold in account.holds.iter().filter(|hold| hold.agent == agent) {
    if let Some(key) = &hold.key {
      let amount = budget_owner::lost_amount(true, hold.amount.cost_micros)?;
      add_lost(&mut lost, key, amount);
    }
  }
  let acct = account
    .holds
    .iter()
    .filter(|hold| hold.agent == agent)
    .try_fold(account.to_acct(), |acct, hold| {
      core::settle(hold.id, to_amt(hold.amount), &acct)
    })?;
  Ok((Account::from_acct(&acct, account.holds, None)?, lost))
}

fn recover_state(mut state: State, agent: &str) -> Result<State, LedgerError> {
  let account = std::mem::take(&mut state.account);
  let (account, lost) = settle_held(account, agent)?;
  state.account = account;
  for (key, amount) in lost {
    add_lost(&mut state.lost, &key, amount);
  }
  Ok(state)
}

fn reset(members: BTreeMap<String, Member>, phase: BudgetPhase) -> BTreeMap<String, Member> {
  let mut members = members;
  for member in members.values_mut() {
    member.phase = phase;
    member.short = None;
  }
  members
}

pub(super) fn resume(members: BTreeMap<String, Member>) -> BTreeMap<String, Member> {
  reset(members, BudgetPhase::Working)
}

pub(super) fn step(state: State, op: &Op) -> Result<(State, Outcome), LedgerError> {
  match op {
    Op::Open {
      agent,
      limits,
      deadline_ms,
      parent,
      run,
    } => step_open(
      state,
      agent,
      limits,
      *deadline_ms,
      parent.as_ref(),
      run.as_ref(),
    ),
    Op::Renew {
      limits,
      run,
      now_ms,
      mark,
      program_runs,
      next_run,
    } => step_renew(state, limits, run, *now_ms, *mark, *program_runs, next_run),
    Op::NextRun { next_run } => Ok(step_next_run(state, next_run)),
    Op::PlanWrap { agent, plan } => Ok((runs::plan_wrapped(state, agent, plan)?, Outcome::Done)),
    Op::Join { agent, parent } => step_join(state, agent, parent),
    Op::Reserve {
      id,
      agent,
      use_,
      label,
      key,
      now_ms,
      keep,
      step,
      share,
      offers,
    } => step_reserve(
      state,
      ReserveRequest {
        id: *id,
        agent,
        use_: *use_,
        label,
        key: key.as_deref(),
        now_ms: *now_ms,
        keep: *keep,
        step: *step,
        share: *share,
        offers,
      },
    ),
    Op::Settle { id, actual } => step_settle(state, *id, *actual),
    Op::Lose { id } => step_lose(state, *id),
    Op::Recover { agent } => Ok((recover_state(state, agent)?, Outcome::Done)),
    Op::Release { agent } => step_release(state, agent),
    Op::Carve {
      agent,
      child,
      carve,
      limits,
      now_ms,
    } => step_carve(state, agent, child, *carve, limits, *now_ms),
    Op::Return { account, .. } => step_return(state, account),
    Op::Reclaim { child, account, .. } => step_reclaim(state, child, account),
    Op::Fund {
      amount,
      parent,
      now_ms,
    } => step_fund(state, amount, parent.as_ref(), *now_ms),
    Op::Limit { limits, now_ms } => step_limit(state, limits, *now_ms),
  }
}

pub(super) fn checked_amounts(
  limits: &BudgetLimits,
  until: u64,
) -> Result<BudgetAmounts, LedgerError> {
  let amounts = limits_amounts(limits);
  let too_large = std::iter::once(until)
    .chain(
      BudgetDimension::ALL
        .into_iter()
        .map(|dimension| amounts.get(dimension)),
    )
    .any(|value| value > BUDGET_AMOUNT_MAX);
  if too_large {
    return Err(LedgerError::TooLarge);
  }
  Ok(amounts)
}

fn step_open(
  mut state: State,
  agent: &str,
  limits: &BudgetLimits,
  deadline_ms: Option<u64>,
  parent: Option<&crate::record::ParentRef>,
  run: Option<&RunRecord>,
) -> Result<(State, Outcome), LedgerError> {
  if !state.account.holds.is_empty() {
    return Err(LedgerError::OpenHolds);
  }
  let lost = std::mem::take(&mut state.lost);
  let until = deadline_ms.unwrap_or(BUDGET_AMOUNT_MAX);
  let amounts = checked_amounts(limits, until)?;
  let mut members = resume(state.members);
  members.entry(agent.to_owned()).or_default().parent = None;
  let opened = core::fund(
    core::Ask {
      amt: to_amt(amounts),
      ms: until,
    },
    &core::Acct::default(),
  )?;
  let next = State {
    account: Account::from_acct(&opened, state.account.holds, None)?,
    limits: *limits,
    next_id: state.next_id,
    next_carve: state.next_carve,
    members,
    parent: parent.cloned(),
    run: run.cloned(),
    lost,
    ..State::default()
  };
  Ok((next, Outcome::Done))
}

fn step_renew(
  state: State,
  limits: &BudgetLimits,
  run: &RunRecord,
  now_ms: u64,
  mark: BudgetAmounts,
  program_runs: u64,
  next_run: &eukhe_types::budget::NextRun,
) -> Result<(State, Outcome), LedgerError> {
  Ok((
    State {
      next_run: next_run.clone(),
      ..runs::renewed(state, limits, run, now_ms, mark, program_runs)?
    },
    Outcome::Done,
  ))
}

fn step_next_run(next: State, next_run: &eukhe_types::budget::NextRun) -> (State, Outcome) {
  (
    State {
      next_run: next_run.clone(),
      ..next
    },
    Outcome::Done,
  )
}

fn step_join(state: State, agent: &str, parent: &str) -> Result<(State, Outcome), LedgerError> {
  if !state.members.contains_key(parent) {
    return Err(LedgerError::NotMember(parent.to_owned()));
  }
  let mut members = state.members;
  members.entry(agent.to_owned()).or_insert_with(|| Member {
    parent: Some(parent.to_owned()),
    ..Member::default()
  });
  Ok((State { members, ..state }, Outcome::Done))
}

fn step_settle(
  state: State,
  id: u64,
  actual: BudgetAmounts,
) -> Result<(State, Outcome), LedgerError> {
  let acct = state.account.to_acct();
  let settled = core::settle(id, to_amt(mask(actual, &state.limits)), &acct)?;
  let tally = if state.run.is_some() && state.account.holds.iter().any(|hold| hold.id == id) {
    add(state.tally, unlimited(actual, &state.limits))
  } else {
    state.tally
  };
  Ok((
    State {
      account: Account::from_acct(&settled, state.account.holds, None)?,
      tally,
      ..state
    },
    Outcome::Done,
  ))
}

fn step_lose(state: State, id: u64) -> Result<(State, Outcome), LedgerError> {
  let Some(hold) = state
    .account
    .holds
    .iter()
    .find(|hold| hold.id == id)
    .cloned()
  else {
    return Ok((state, Outcome::Done));
  };
  let acct = state.account.to_acct();
  let settled = core::settle(id, to_amt(hold.amount), &acct)?;
  let account = Account::from_acct(&settled, state.account.holds, None)?;
  let tally = if state.run.is_some() {
    add(state.tally, unlimited(hold.amount, &state.limits))
  } else {
    state.tally
  };
  let mut next = State {
    account,
    tally,
    ..state
  };
  let lost = budget_owner::lost_amount(hold.key.is_some(), hold.amount.cost_micros)?;
  if let Some(key) = hold.key {
    if lost > 0 {
      add_lost(&mut next.lost, &key, lost);
    }
  }
  Ok((next, Outcome::Done))
}

fn step_release(state: State, agent: &str) -> Result<(State, Outcome), LedgerError> {
  let recover = recover_state(state, agent)?;
  let mut members = recover.members;
  if let Some(up) = members.get(agent).and_then(|member| member.parent.clone()) {
    members.remove(agent);
    members
      .values_mut()
      .filter(|member| member.parent.as_deref() == Some(agent))
      .for_each(|member| member.parent = Some(up.clone()));
  }
  Ok((State { members, ..recover }, Outcome::Done))
}

#[derive(Clone, Copy)]
struct ReserveRequest<'a> {
  id: u64,
  agent: &'a str,
  use_: Use,
  label: &'a str,
  key: Option<&'a str>,
  now_ms: u64,
  keep: BudgetAmounts,
  step: BudgetAmounts,
  share: u64,
  offers: &'a [BudgetAmounts],
}

fn step_reserve(
  mut state: State,
  request: ReserveRequest<'_>,
) -> Result<(State, Outcome), LedgerError> {
  let base = above(&state, request.agent);
  let Some(member) = state.members.get_mut(request.agent) else {
    return Err(::core::convert::Into::into(LedgerError::NotMember(
      request.agent.to_owned(),
    )));
  };
  let acct = state.account.to_acct();
  let (start, grant) = reserve_grant(&state.limits, base, &request, member.phase, &acct)?;
  member.keep = request.keep;
  let outcome = match grant {
    core::Grant::Granted {
      index,
      ask,
      acct,
      low,
    } => {
      let amount = from_ask(ask);
      state.account = Account::from_acct(
        &acct,
        state.account.holds,
        Some(HoldRecord {
          id: request.id,
          agent: request.agent.to_owned(),
          amount,
          key: request.key.map(str::to_owned),
        }),
      )?;
      state.next_id = request.id.saturating_add(1);
      if request.label.starts_with(PROGRAM_LABEL) && state.run.is_some() {
        state.program_runs = state.program_runs.saturating_add(1);
      }
      Outcome::Granted {
        index: start + index,
        amount,
        low,
      }
    }
    core::Grant::Refused { why, phase } => {
      member.phase = phase;
      if let (core::Why::Short(dim), Use::Work | Use::Final) = (why, request.use_) {
        member.short = Some(dim);
      }
      Outcome::Refused { refusal: why }
    }
  };
  Ok((state, outcome))
}

fn reserve_grant(
  limits: &BudgetLimits,
  base: BudgetAmounts,
  request: &ReserveRequest<'_>,
  phase: BudgetPhase,
  acct: &core::Acct,
) -> Result<(usize, core::Grant), LedgerError> {
  let offers: Vec<core::Ask> = request
    .offers
    .iter()
    .map(|offer| to_ask(mask(*offer, limits)))
    .collect();
  let base = to_ask(mask(base, limits));
  let keep = to_ask(mask(request.keep, limits));
  let Some((want, less)) = offers.split_first() else {
    return Err(::core::convert::Into::into(LedgerError::NoOffer));
  };
  let start = core::share_start(
    request.share,
    request.use_,
    base,
    keep,
    *want,
    less,
    acct.free,
    request.now_ms,
    acct.until,
  )?;
  let Some((want, less)) = offers.get(start..).and_then(<[core::Ask]>::split_first) else {
    return Err(::core::convert::Into::into(LedgerError::NoOffer));
  };
  let grant = core::reserve(
    request.use_,
    phase,
    request.id,
    request.now_ms,
    base,
    keep,
    to_ask(mask(request.step, limits)),
    *want,
    less,
    acct,
  )?;
  Ok((start, grant))
}

fn step_carve(
  state: State,
  agent: &str,
  child: &str,
  carve: u64,
  limits: &BudgetLimits,
  now_ms: u64,
) -> Result<(State, Outcome), LedgerError> {
  let Some(member) = state.members.get(agent) else {
    return Err(::core::convert::Into::into(LedgerError::NotMember(
      agent.to_owned(),
    )));
  };
  let acct = state.account.to_acct();
  let want = core::Ask {
    amt: to_amt(mask(limits_amounts(limits), &state.limits)),
    ms: limits.time_ms.map_or_else(
      || BUDGET_AMOUNT_MAX.saturating_sub(now_ms),
      |ms| ms.min(BUDGET_AMOUNT_MAX),
    ),
  };
  let base = mask(add(member.keep, above(&state, agent)), &state.limits);
  match core::carve(member.phase, now_ms, want, to_ask(base), &acct)? {
    core::Carve::Carved {
      parent,
      child: carved,
    } => {
      let account = Account::from_acct(&parent, state.account.holds, None)?;
      let lent = if let Some(before) = state.children.get(child) {
        let until = before.until.max(carved.until);
        ChildCarve {
          carve,
          agent: agent.to_owned(),
          limits: raise(
            before.limits,
            limits_amounts(limits).with(BudgetDimension::Time, until.saturating_sub(before.until)),
          )?,
          until,
        }
      } else {
        ChildCarve {
          carve,
          agent: agent.to_owned(),
          limits: *limits,
          until: carved.until,
        }
      };
      let mut children = state.children;
      children.insert(child.to_owned(), lent);
      Ok((
        State {
          account,
          next_carve: carve.saturating_add(1),
          children,
          ..state
        },
        Outcome::Done,
      ))
    }
    core::Carve::Kept(why) => Ok((state, Outcome::Refused { refusal: why })),
  }
}

fn close_into(
  state: State,
  child: &core::Acct,
  parent: &core::Acct,
  on_closed: impl FnOnce(State, core::Acct, core::Acct) -> Result<State, LedgerError>,
) -> Result<(State, Outcome), LedgerError> {
  match core::close(child, parent)? {
    core::Close::Closed { parent, child } => Ok((on_closed(state, child, parent)?, Outcome::Done)),
    core::Close::Busy => Ok((
      state,
      Outcome::Refused {
        refusal: core::Why::Held,
      },
    )),
  }
}

fn step_return(state: State, account: &Account) -> Result<(State, Outcome), LedgerError> {
  if !state.account.holds.is_empty() {
    return Err(LedgerError::OpenHolds);
  }
  let returned_acct = account.to_acct();
  close_into(
    state,
    &returned_acct,
    &core::Acct::default(),
    |state, child, _| {
      let account = Account::from_acct(&child, state.account.holds, None)?;
      let limits = BudgetDimension::ALL
        .into_iter()
        .fold(state.limits, |limits, dimension| {
          limits.with(dimension, limits.get(dimension).map(|_| 0))
        });
      let returned = account.clone();
      let members = reset(state.members, BudgetPhase::Exhausted);
      Ok(State {
        account,
        limits,
        members,
        parent: None,
        returned: Some(returned),
        ..state
      })
    },
  )
}

fn step_reclaim(
  state: State,
  child: &str,
  account: &Account,
) -> Result<(State, Outcome), LedgerError> {
  if !state.account.holds.is_empty() {
    return Err(LedgerError::OpenHolds);
  }
  let acct = state.account.to_acct();
  let handed = Account {
    free: mask(account.free, &state.limits),
    spent: mask(account.spent, &state.limits),
    lent: mask(account.lent, &state.limits),
    over: mask(account.over, &state.limits),
    holds: account.holds.clone(),
    until: account.until,
  };
  let handed_acct = handed.to_acct();
  close_into(state, &handed_acct, &acct, |state, _, parent| {
    let account = Account::from_acct(&parent, state.account.holds, None)?;
    let mut children = state.children;
    children.remove(child);
    Ok(State {
      account,
      children,
      ..state
    })
  })
}

pub(super) fn new_limits<'a>(
  before: &'a BudgetLimits,
  after: &'a BudgetLimits,
) -> impl Iterator<Item = (BudgetDimension, u64)> + 'a {
  BudgetDimension::ALL.into_iter().filter_map(|dimension| {
    if let (None, Some(limit)) = (before.get(dimension), after.get(dimension)) {
      Some((dimension, limit))
    } else {
      None
    }
  })
}

fn funded(
  state: State,
  limits: BudgetLimits,
  amount: BudgetAmounts,
  extension_ms: u64,
  new_deadline_ms: Option<u64>,
) -> Result<(State, Outcome), LedgerError> {
  let funded = core::fund(
    core::Ask {
      amt: to_amt(amount),
      ms: extension_ms,
    },
    &state.account.to_acct(),
  )?;
  let mut account = Account::from_acct(&funded, state.account.holds, None)?;
  if let Some(until) = new_deadline_ms {
    if until > BUDGET_AMOUNT_MAX {
      return Err(LedgerError::TooLarge);
    }
    account.until = until;
  }
  let run = runs::set_where_limited(state.run, &state.limits, &limits);
  Ok((
    State {
      account,
      limits,
      run,
      ..state
    },
    Outcome::Done,
  ))
}

fn step_fund(
  mut state: State,
  amount: &BudgetAmounts,
  parent: Option<&crate::record::ParentRef>,
  now_ms: u64,
) -> Result<(State, Outcome), LedgerError> {
  let limits = raise(state.limits, *amount)?;
  let (ms, deadline) = if state.limits.time_ms.is_some() {
    (amount.time_ms, None)
  } else {
    (0, deadline_ms(&limits, now_ms))
  };
  if state.account.until.saturating_add(ms) > BUDGET_AMOUNT_MAX {
    return Err(LedgerError::TooLarge);
  }
  state.members = resume(state.members);
  if let Some(parent) = parent {
    state.parent = Some(parent.clone());
    state.returned = None;
  }
  funded(state, limits, *amount, ms, deadline)
}

fn step_limit(
  state: State,
  limits: &BudgetLimits,
  now_ms: u64,
) -> Result<(State, Outcome), LedgerError> {
  let (new, limits) = new_limits(&state.limits, limits).fold(
    (BudgetLimits::default(), state.limits),
    |(new, limits), (dimension, value)| {
      (
        new.with(dimension, Some(value)),
        limits.with(dimension, Some(value)),
      )
    },
  );
  let amounts = checked_amounts(&new, 0)?;
  let deadline = deadline_ms(&new, now_ms);
  funded(state, limits, amounts, 0, deadline)
}
