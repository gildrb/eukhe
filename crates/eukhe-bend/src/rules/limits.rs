use crate::rules::budget::{
  get_acct, get_dimension, put_acct, put_amt, put_ask, Acct, Amt, Ask, Dim,
};
use crate::wire::{Reader, WireError, Writer};
use crate::{Entry, Error};
pub use eukhe_types::budget::{AuthClass as Auth, BudgetLimitsMode as Toggle, RunKind as Kind};
use eukhe_types::budget::{LimitValue, RunLimits};

/// Where a dimension's limit came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Src {
  /// Nothing set it: until finished (the default).
  UntilFinished,
  /// The principal set it for this run.
  Set,
  /// The limits profile (limits on).
  LimitsProfile,
  /// The principal's profile for the kind (limits on).
  Profile,
  /// The preset at this place among the presets given to [`fill`].
  Preset(usize),
}

/// A source per dimension, in the order of [`RunLimits`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Srcs {
  pub cost: Src,
  pub tok: Src,
  pub ms: Src,
  pub calls: Src,
  pub reqs: Src,
}

/// A run's limits, every dimension filled, and their sources.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Filled {
  pub lims: RunLimits,
  pub srcs: Srcs,
}

/// A shipped preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scale {
  /// A quarter of the limits profile.
  Quick,
  /// Four times the limits profile.
  Deep,
}

/// A plan quota window's last reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
  pub label: String,
  /// Used, in permille (may pass 1000).
  pub used_permille: u64,
}

/// The windows to tell of now and the labels told of since.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
  /// Places in the windows given, in order.
  pub now: Vec<usize>,
  /// The labels told of: the next call's `told`.
  pub told: Vec<String>,
}

/// A key of a `/b` pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
  Cost,
  Tokens,
  Time,
  Calls,
  Requests,
}

/// The `/b` prefix of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prefix {
  /// The presets named (places in the names given, in order), the
  /// `key=value` pairs (each value with its full-width chars read as
  /// ASCII and `,` as `.`), and the rest of the message verbatim. A
  /// message with no `/b` prefix is all `rest`.
  Read {
    presets: Vec<usize>,
    pairs: Vec<(Key, String)>,
    rest: String,
  },
  /// A pair with an empty value or a key given twice: the word as typed.
  Refused { word: String },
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
    // `tag_of` answers a tag below 3: this is 2.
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
    // `tag_of` answers a tag below 5: this is 4.
    _ => Src::Preset(r.count()?),
  })
}

/// The limits of a run of `kind` paid by `auth`: per dimension `set` (the
/// principal's limits for this run), else the last of `presets` (in the
/// order typed) that gives it, else with `toggle` on `own` (the
/// principal's profile for the kind), else the limits profile, else
/// unlimited until finished.
///
/// # Errors
///
/// A number past the wire, or a failure of the compiled core.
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

/// The limits profile of `kind` paid by `auth`: time, tool calls (unset
/// for a local model) and model requests; money and tokens unset.
///
/// # Errors
///
/// A failure of the compiled core.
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

/// The shipped preset `scale` of `kind` paid by `auth`.
///
/// # Errors
///
/// A failure of the compiled core.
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

/// The place of the first window whose used permille is at or past
/// `1000 - reserve_permille`, if any.
///
/// # Errors
///
/// A number past the wire, or a failure of the compiled core.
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

/// The windows to tell of: each reading at or past `1000 -
/// reserve_permille` whose label is not in `told`; a reading below it
/// takes its label out of `told`.
///
/// # Errors
///
/// A number or string past the wire, or a failure of the compiled core.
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

/// The first dimension in which `lims` cannot hold the run's first work
/// request `first` with its final-answer reserve `keep`, if any; an
/// unbounded dimension holds anything.
///
/// # Errors
///
/// A number past the wire, or a failure of the compiled core.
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

/// `acct` set to `lims`: free in each bounded dimension becomes its limit
/// less what the run used (spent since `mark`, the account's spent when
/// the run started; held; lent), a time limit puts the deadline at `now`
/// (Unix ms) plus it; spent, lent, the overrun and the holds stay.
///
/// # Errors
///
/// A number past the wire, or a failure of the compiled core.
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

/// The `/b` prefix of `text`, with `names` the preset names.
///
/// # Errors
///
/// A string past the wire, or a failure of the compiled core.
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
