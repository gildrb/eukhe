use crate::wire::{Reader, WireError, Writer};
use crate::{Entry, Error};
pub use eukhe_types::budget::{
  BudgetDimension as Dim, BudgetPhase as Phase, BudgetRefusal as Why, BudgetUse as Use,
};

/// An amount in each spent dimension: money, tokens, tool calls, model
/// requests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Amt {
  pub cost: u64,
  pub tok: u64,
  pub calls: u64,
  pub reqs: u64,
}

/// What a reservation asks for: an amount and how long it may run (ms).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Ask {
  pub amt: Amt,
  pub ms: u64,
}

/// An open reservation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hold {
  pub id: u64,
  pub amt: Amt,
}

/// The ledger of one account: what is free, spent, lent and overrun, the
/// open holds, the deadline (Unix ms).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Acct {
  pub free: Amt,
  pub spent: Amt,
  pub lent: Amt,
  pub over: Amt,
  pub holds: Vec<Hold>,
  pub until: u64,
}

/// The answer to a reservation.
// One answer per reservation, read at once and never stored (as `Carve`).
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Grant {
  /// The offer at `index` is held under the id; `low` says two steps of
  /// the agent's largest recent step (this one and one more), started
  /// now, with the reserves, would not fit what was free before the
  /// grant: the agent's budget runs low. Never low for a zero step.
  Granted {
    index: usize,
    ask: Ask,
    acct: Acct,
    low: bool,
  },
  /// Nothing is held; `phase` is the agent's phase after the refusal (it
  /// moves when no offer fits).
  Refused { why: Why, phase: Phase },
}

/// The answer to a carve.
// One answer per carve, read at once and never stored: boxing the
// accounts would only add an allocation to every carve.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Carve {
  Carved { parent: Acct, child: Acct },
  Kept(Why),
}

/// The answer to a close.
// One answer per close, read at once and never stored (as `Carve`).
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Close {
  Closed {
    parent: Acct,
    child: Acct,
  },
  /// The child has an open reservation or a live child of its own.
  Busy,
}

pub(crate) fn put_amt(w: &mut Writer, amt: Amt) {
  w.nat(amt.cost).nat(amt.tok).nat(amt.calls).nat(amt.reqs);
}

pub(crate) fn put_ask(w: &mut Writer, ask: Ask) {
  put_amt(w, ask.amt);
  w.nat(ask.ms);
}

fn put_phase(w: &mut Writer, phase: Phase) {
  w.tag(phase as u32);
}

pub(crate) fn put_acct(w: &mut Writer, acct: &Acct) {
  put_amt(w, acct.free);
  put_amt(w, acct.spent);
  put_amt(w, acct.lent);
  put_amt(w, acct.over);
  w.count(acct.holds.len());
  for hold in &acct.holds {
    w.nat(hold.id);
    put_amt(w, hold.amt);
  }
  w.nat(acct.until);
}

fn get_amt(r: &mut Reader<'_>) -> Result<Amt, WireError> {
  Ok(Amt {
    cost: r.nat()?,
    tok: r.nat()?,
    calls: r.nat()?,
    reqs: r.nat()?,
  })
}

fn get_ask(r: &mut Reader<'_>) -> Result<Ask, WireError> {
  Ok(Ask {
    amt: get_amt(r)?,
    ms: r.nat()?,
  })
}

fn get_phase(r: &mut Reader<'_>) -> Result<Phase, WireError> {
  r.choice(
    "a budget phase",
    &[Phase::Working, Phase::WrapUp, Phase::Exhausted],
  )
}

pub(crate) fn get_acct(r: &mut Reader<'_>) -> Result<Acct, WireError> {
  let free = get_amt(r)?;
  let spent = get_amt(r)?;
  let lent = get_amt(r)?;
  let over = get_amt(r)?;
  let holds = r.list(|r| {
    Ok(Hold {
      id: r.nat()?,
      amt: get_amt(r)?,
    })
  })?;
  Ok(Acct {
    free,
    spent,
    lent,
    over,
    holds,
    until: r.nat()?,
  })
}

pub(super) fn get_dimension(r: &mut Reader<'_>) -> Result<Dim, WireError> {
  r.choice("a budget dimension", &Dim::ALL)
}

fn get_why(r: &mut Reader<'_>) -> Result<Why, WireError> {
  Ok(match r.tag_of(3, "a budget refusal")? {
    0 => Why::Short(get_dimension(r)?),
    1 => Why::Held,
    // `tag_of` answers a tag below 3: this is 2.
    _ => Why::Stopped,
  })
}

/// Reserves under `id`, for an agent in `phase` at `now` (Unix ms), the
/// first of `want` and then `less` that fits what is free in `acct` and
/// ends before its deadline, leaving `base` (the final-answer reserves of
/// the agents above) and, for work and a side request, `keep` (the agent's
/// own). `step` is the agent's largest recent step as actually spent (per
/// dimension the largest spend of a recent step, the duration of its
/// longest), zero before its first step finished; the grant is low when
/// two such steps would not fit.
///
/// # Errors
///
/// A number past the wire, or a failure of the compiled core.
// The core's request, field for field (bend/ffi_budget.bend): bundling
// them would only restate the wire.
#[allow(clippy::too_many_arguments)]
pub fn reserve(
  use_: Use,
  phase: Phase,
  id: u64,
  now: u64,
  base: Ask,
  keep: Ask,
  step: Ask,
  want: Ask,
  less: &[Ask],
  acct: &Acct,
) -> Result<Grant, Error> {
  Entry::Budget.try_decide(
    |w| {
      w.tag(0).tag(use_ as u32);
      put_phase(w, phase);
      w.nat(id).nat(now);
      put_ask(w, base);
      put_ask(w, keep);
      put_ask(w, step);
      put_ask(w, want);
      w.list(less, |w, offer| {
        put_ask(w, *offer);
      });
      put_acct(w, acct);
    },
    |r| {
      Ok(if r.tag_of(2, "a budget grant")? == 0 {
        let index = r.count()?;
        let ask = get_ask(r)?;
        let acct = get_acct(r)?;
        let low = r.bool()?;
        Grant::Granted {
          index,
          ask,
          acct,
          low,
        }
      } else {
        let why = get_why(r)?;
        let phase = get_phase(r)?;
        Grant::Refused { why, phase }
      })
    },
  )
}

/// The account after the actual spend `spend` replaced what `id` held; an
/// id that is not held changes nothing.
///
/// # Errors
///
/// A number past the wire, or a failure of the compiled core.
pub fn settle(id: u64, spend: Amt, acct: &Acct) -> Result<Acct, Error> {
  Entry::Budget.try_decide(
    |w| {
      w.tag(1).nat(id);
      put_amt(w, spend);
      put_acct(w, acct);
    },
    get_acct,
  )
}

/// Carves, for an agent in `phase` at `now`, a child's own budget `want`
/// (its amount and its duration from now) out of `acct`, which keeps
/// `base` (the reserves of the agents above the child).
///
/// # Errors
///
/// A number past the wire, or a failure of the compiled core.
pub fn carve(phase: Phase, now: u64, want: Ask, base: Ask, acct: &Acct) -> Result<Carve, Error> {
  Entry::Budget.try_decide(
    |w| {
      w.tag(2);
      put_phase(w, phase);
      w.nat(now);
      put_ask(w, want);
      put_ask(w, base);
      put_acct(w, acct);
    },
    |r| {
      Ok(if r.tag_of(2, "a budget carve")? == 0 {
        let parent = get_acct(r)?;
        let child = get_acct(r)?;
        Carve::Carved { parent, child }
      } else {
        Carve::Kept(get_why(r)?)
      })
    },
  )
}

/// Closes the idle `child` into `parent`: what it has free returns, its
/// spend becomes the parent's; the child is left empty, its deadline
/// passed.
///
/// # Errors
///
/// A number past the wire, or a failure of the compiled core.
pub fn close(child: &Acct, parent: &Acct) -> Result<Close, Error> {
  Entry::Budget.try_decide(
    |w| {
      w.tag(3);
      put_acct(w, child);
      put_acct(w, parent);
    },
    |r| {
      Ok(if r.tag_of(2, "a budget close")? == 0 {
        let parent = get_acct(r)?;
        let child = get_acct(r)?;
        Close::Closed { parent, child }
      } else {
        Close::Busy
      })
    },
  )
}

/// The account after `n` more budget and `n`'s duration more time: an
/// overrun is repaid first.
///
/// # Errors
///
/// A number past the wire, or a failure of the compiled core.
pub fn fund(n: Ask, acct: &Acct) -> Result<Acct, Error> {
  Entry::Budget.try_decide(
    |w| {
      w.tag(4);
      put_ask(w, n);
      put_acct(w, acct);
    },
    get_acct,
  )
}

/// The place among `want` and then `less` (0: `want`) that a reservation
/// of an agent drawing from a shared account starts from
/// (`bend/budget_share.bend`, entry `bend/ffi_budget_share.bend`; laws
/// `laws/budget_share.bend`). `n` is the number of the account's Working
/// agents that hold nothing, the asker among them (0 counts as 1). For
/// work and a side request: the first offer that fits `free` by `until`
/// with `base` and `keep` (as [`reserve`] tests it) and is within the
/// agent's share, in money and in tokens at most what is free past `base`
/// and `keep` divided by `n`; when none that fits is, the last offer that
/// fits. A final answer is not shared: the first offer that fits. When no
/// offer fits, 0. Reserving the offers from that place on is granted
/// exactly when reserving all of them would be.
///
/// # Errors
///
/// A number past the wire, or a failure of the compiled core.
// The core's request, field for field (bend/ffi_budget_share.bend):
// bundling them would only restate the wire.
#[allow(clippy::too_many_arguments)]
pub fn share_start(
  n: u64,
  use_: Use,
  base: Ask,
  keep: Ask,
  want: Ask,
  less: &[Ask],
  free: Amt,
  now: u64,
  until: u64,
) -> Result<usize, Error> {
  let mut request = Writer::new();
  request.nat(n).tag(use_ as u32);
  put_ask(&mut request, base);
  put_ask(&mut request, keep);
  put_ask(&mut request, want);
  request.list(less, |w, offer| {
    put_ask(w, *offer);
  });
  put_amt(&mut request, free);
  request.nat(now).nat(until);
  Entry::BudgetShare.query(&mut request, crate::wire::read_count)
}

#[cfg(test)]
#[path = "budget_tests.rs"]
mod tests;
