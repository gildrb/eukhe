use crate::rules::budget::{
  get_acct, get_dimension, put_acct, put_amt, put_ask, Acct, Amt, Ask, Dim,
};
use crate::wire::{Reader, WireError, Writer};
use crate::{Entry, Error};
pub use eukhe_types::budget::{AuthClass as Auth, BudgetLimitsMode as Toggle, RunKind as Kind};
use eukhe_types::budget::{LimitValue, RunLimits};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Src {
  UntilFinished,
  Set,
  LimitsProfile,
  Profile,
  Preset(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Srcs {
  pub cost: Src,
  pub tok: Src,
  pub ms: Src,
  pub calls: Src,
  pub reqs: Src,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Filled {
  pub lims: RunLimits,
  pub srcs: Srcs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scale {
  Quick,
  Deep,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
  pub label: String,
  pub used_permille: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
  pub now: Vec<usize>,
  pub told: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
  Cost,
  Tokens,
  Time,
  Calls,
  Requests,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prefix {
  Read {
    presets: Vec<usize>,
    pairs: Vec<(Key, String)>,
    rest: String,
  },
  Refused {
    word: String,
  },
}

fn put_kind(w: &mut Writer, kind: Kind) {
  w.tag(kind as u32);
}

fn put_auth(w: &mut Writer, auth: Auth) {
  w.tag(auth as u32);
}

fn put_val(w: &mut Writer, val: Option<LimitValue>) {
  match val {
    None => w.tag(0),
    Some(LimitValue::At(n)) => w.tag(1).nat(n),
    Some(LimitValue::Unlimited) => w.tag(2),
  };
}

fn put_lims(w: &mut Writer, lims: &RunLimits) {
  put_val(w, lims.cost_micros);
  put_val(w, lims.tokens);
  put_val(w, lims.time_ms);
  put_val(w, lims.tool_calls);
  put_val(w, lims.requests);
}

fn get_val(r: &mut Reader<'_>) -> Result<Option<LimitValue>, WireError> {
  Ok(match r.tag_of(3, "a limit")? {
    0 => None,
    1 => Some(LimitValue::At(r.nat()?)),
    _ => Some(LimitValue::Unlimited),
  })
}

fn get_lims(r: &mut Reader<'_>) -> Result<RunLimits, WireError> {
  Ok(RunLimits {
    cost_micros: get_val(r)?,
    tokens: get_val(r)?,
    time_ms: get_val(r)?,
    tool_calls: get_val(r)?,
    requests: get_val(r)?,
  })
}

fn get_src(r: &mut Reader<'_>) -> Result<Src, WireError> {
  Ok(match r.tag_of(5, "a limit source")? {
    0 => Src::UntilFinished,
    1 => Src::Set,
    2 => Src::LimitsProfile,
    3 => Src::Profile,
    _ => Src::Preset(r.count()?),
  })
}

/// # Errors
pub fn fill(
  toggle: Toggle,
  kind: Kind,
  auth: Auth,
  set: &RunLimits,
  presets: &[RunLimits],
  own: &RunLimits,
) -> Result<Filled, Error> {
  Entry::Limits.try_decide(
    |w| {
      w.tag(0).bool(toggle == Toggle::On);
      put_kind(w, kind);
      put_auth(w, auth);
      put_lims(w, set);
      w.list(presets, |w, preset| {
        put_lims(w, preset);
      });
      put_lims(w, own);
    },
    |r| {
      let lims = get_lims(r)?;
      Ok(Filled {
        lims,
        srcs: Srcs {
          cost: get_src(r)?,
          tok: get_src(r)?,
          ms: get_src(r)?,
          calls: get_src(r)?,
          reqs: get_src(r)?,
        },
      })
    },
  )
}

/// # Errors
pub fn profile(kind: Kind, auth: Auth) -> Result<RunLimits, Error> {
  Entry::Limits.try_decide(
    |w| {
      w.tag(1);
      put_kind(w, kind);
      put_auth(w, auth);
    },
    get_lims,
  )
}

/// # Errors
pub fn preset(scale: Scale, kind: Kind, auth: Auth) -> Result<RunLimits, Error> {
  Entry::Limits.try_decide(
    |w| {
      w.tag(2).tag(scale as u32);
      put_kind(w, kind);
      put_auth(w, auth);
    },
    get_lims,
  )
}

/// # Errors
pub fn plan_wraps(used_permille: &[u64], reserve_permille: u64) -> Result<Option<usize>, Error> {
  Entry::Limits.try_decide(
    |w| {
      w.tag(3).count(used_permille.len());
      for used in used_permille {
        w.nat(*used);
      }
      w.nat(reserve_permille);
    },
    |r| r.optional(Reader::count),
  )
}

/// # Errors
pub fn plan_notice(
  windows: &[Window],
  reserve_permille: u64,
  told: &[String],
) -> Result<Told, Error> {
  Entry::Limits.try_decide(
    |w| {
      w.tag(4).count(windows.len());
      for window in windows {
        w.str(&window.label).nat(window.used_permille);
      }
      w.nat(reserve_permille).count(told.len());
      for label in told {
        w.str(label);
      }
    },
    |r| {
      Ok(Told {
        now: r.list(Reader::count)?,
        told: r.list(crate::wire::read_string)?,
      })
    },
  )
}

/// # Errors
pub fn floor(lims: &RunLimits, first: Ask, keep: Ask) -> Result<Option<Dim>, Error> {
  Entry::Limits.try_decide(
    |w| {
      w.tag(5);
      put_lims(w, lims);
      put_ask(w, first);
      put_ask(w, keep);
    },
    |r| r.optional(get_dimension),
  )
}

/// # Errors
pub fn renew(lims: &RunLimits, mark: Amt, now: u64, acct: &Acct) -> Result<Acct, Error> {
  Entry::Limits.try_decide(
    |w| {
      w.tag(6);
      put_lims(w, lims);
      put_amt(w, mark);
      w.nat(now);
      put_acct(w, acct);
    },
    get_acct,
  )
}

/// # Errors
pub fn prefix(text: &str, names: &[&str]) -> Result<Prefix, Error> {
  Entry::Limits.try_decide(
    |w| {
      w.tag(7).str(text).count(names.len());
      for name in names {
        w.str(name);
      }
    },
    |r| {
      if r.tag_of(2, "a prefix")? == 1 {
        return Ok(Prefix::Refused {
          word: r.str()?.to_string(),
        });
      }
      let presets = r.list(Reader::count)?;
      let pairs = r.list(|r| {
        let key = r.choice(
          "a limit key",
          &[Key::Cost, Key::Tokens, Key::Time, Key::Calls, Key::Requests],
        )?;
        Ok((key, r.str()?.to_string()))
      })?;
      Ok(Prefix::Read {
        presets,
        pairs,
        rest: r.str()?.to_string(),
      })
    },
  )
}

#[cfg(test)]
#[path = "limits_tests.rs"]
mod tests;
