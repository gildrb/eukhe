use std::fmt;

use crate::wire::{Reader, WireError, Writer};
use crate::{Entry, Error, Stepper};

pub use eukhe_types::autoresearch::{Config, Direction, Event, Mode, Status};

/// An exact decimal metric, as a `METRIC <name>=<value>` line printed it,
/// in canonical form (no leading zero digit, no trailing zero after the
/// point, zero not negative); at most 15 significant digits. Only the
/// core makes one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metric {
  negative: bool,
  digits: u64,
  scale: u32,
}

impl Metric {
  /// Below zero.
  #[must_use]
  pub fn negative(&self) -> bool {
    self.negative
  }

  /// The significant digits as one number: 125 for `-12.5`.
  #[must_use]
  pub fn digits(&self) -> u64 {
    self.digits
  }

  /// How many of the digits follow the point: 1 for `-12.5`.
  #[must_use]
  pub fn scale(&self) -> u32 {
    self.scale
  }
}

impl fmt::Display for Metric {
  /// The canonical text: `0`, `3`, `-12.5`, `0.005`.
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let digits = self.digits.to_string();
    if self.negative {
      f.write_str("-")?;
    }
    let scale = usize::try_from(self.scale).unwrap_or(usize::MAX);
    if scale == 0 {
      f.write_str(&digits)
    } else if digits.len() > scale {
      let (int, frac) = digits.split_at(digits.len() - scale);
      write!(f, "{int}.{frac}")
    } else {
      write!(f, "0.{}{digits}", "0".repeat(scale - digits.len()))
    }
  }
}

/// What the host does to the tree after an accepted event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
  Nothing,
  /// Commit the run's changes.
  Commit,
  /// Restore the tree to HEAD.
  Reset,
}

/// An accepted event: its effect, and whether the segment reached its cap
/// (the mode is then Off).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
  pub effect: Effect,
  pub stopped: bool,
}

/// A refused event: the lab did not change; the text says what to do
/// instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
  pub text: String,
}

/// A run, as a snapshot shows it.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRow {
  pub id: u32,
  pub segment: u32,
  /// None: pending, or abandoned.
  pub status: Option<Status>,
  pub abandoned: bool,
  pub finished: bool,
  /// The primary metric its output printed (the last value).
  pub metric: Option<Metric>,
  /// The other metrics it printed, in first-seen order, last value each.
  pub metrics: Vec<(String, Metric)>,
  /// Exit 0, no timeout.
  pub passed: bool,
  pub flagged: bool,
  pub description: String,
}

/// The lab's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
  pub config: Option<Config>,
  pub segment: u32,
  pub mode: Mode,
  /// Every run, oldest first; the pending one last.
  pub runs: Vec<RunRow>,
  pub pending: Option<u32>,
  /// The segment's first kept run that is not flagged.
  pub baseline: Option<Metric>,
  /// The segment's last kept run that is not flagged: every keep beats
  /// all kept runs before it.
  pub best: Option<Metric>,
  /// How many runs the segment logged (flagged ones too).
  pub logged_in_segment: u32,
  /// |best - baseline| / MAD of the segment's metrics, in tenths.
  pub confidence_tenths: Option<u32>,
}

/// The lab, kept in the compiled core.
#[derive(Debug)]
pub struct Lab {
  stepper: Stepper,
}

/// The request tag of a snapshot.
const SNAPSHOT: u32 = 7;

impl Lab {
  /// A lab with no experiment and no run; the host replays its event log
  /// through [`Lab::step`].
  ///
  /// # Errors
  ///
  /// A failure of the compiled core ([`Error`]): only an inconsistent
  /// build.
  pub fn open() -> Result<Lab, Error> {
    let (stepper, ()) = Stepper::open_with(Entry::Autoresearch, |_| {}, get_open)?;
    Ok(Lab { stepper })
  }

  /// One event: its outcome, or a refusal that leaves the lab as it was.
  ///
  /// # Errors
  ///
  /// A string longer than the wire carries, or a failure of the compiled
  /// core ([`Error`]).
  pub fn step(&mut self, event: &Event) -> Result<Result<Outcome, Refusal>, Error> {
    self.stepper.try_decide(|w| put_event(w, event), get_answer)
  }

  /// The lab's state.
  ///
  /// # Errors
  ///
  /// A failure of the compiled core ([`Error`]): only an inconsistent
  /// build.
  pub fn snapshot(&mut self) -> Result<Snapshot, Error> {
    self.stepper.try_decide(
      |w| {
        w.tag(SNAPSHOT);
      },
      get_snapshot,
    )
  }
}

fn put_strs(w: &mut Writer, xs: &[String]) {
  w.list(xs, |w, x| {
    w.str(x);
  });
}

fn put_config(w: &mut Writer, c: &Config) {
  w.str(&c.name).str(&c.goal).str(&c.metric).str(&c.unit);
  w.tag(c.direction as u32);
  put_strs(w, &c.secondary);
  put_strs(w, &c.scope);
  put_strs(w, &c.off_limits);
  w.optional(c.max_iterations, Writer::u32);
}

fn put_event(w: &mut Writer, e: &Event) {
  match e {
    Event::Init {
      config,
      new_segment,
      harness,
    } => {
      w.tag(0);
      put_config(w, config);
      w.bool(*new_segment).bool(*harness);
    }
    Event::Start { run } => {
      w.tag(1).u32(*run);
    }
    Event::Line { text } => {
      w.tag(2).str(text);
    }
    Event::Finish {
      exit_code,
      timed_out,
    } => {
      w.tag(3)
        .bool(*exit_code < 0)
        .u32(exit_code.unsigned_abs())
        .bool(*timed_out);
    }
    Event::Log {
      status,
      description,
      justification,
      deviations,
    } => {
      w.tag(4).tag(*status as u32).str(description);
      w.optional(justification.as_deref(), Writer::str);
      w.u32(*deviations);
    }
    Event::Flag { run, reason } => {
      w.tag(5).u32(*run).str(reason);
    }
    Event::SetMode(mode) => {
      w.tag(6).tag(*mode as u32);
    }
  }
}

/// The open's reply: a lab opened.
fn get_open(r: &mut Reader<'_>) -> Result<(), WireError> {
  if !r.bool()? {
    return Err(WireError::malformed("an open lab"));
  }
  Ok(())
}

fn get_answer(r: &mut Reader<'_>) -> Result<Result<Outcome, Refusal>, WireError> {
  let answer = if r.tag_of(2, "an answer: taken or refused")? == 0 {
    let effect = r.choice(
      "an effect",
      &[Effect::Nothing, Effect::Commit, Effect::Reset],
    )?;
    let stopped = r.bool()?;
    Ok(Outcome { effect, stopped })
  } else {
    Err(Refusal {
      text: r.str()?.to_string(),
    })
  };
  Ok(answer)
}

fn get_strs(r: &mut Reader<'_>) -> Result<Vec<String>, WireError> {
  r.list(crate::wire::read_string)
}

fn get_config(r: &mut Reader<'_>) -> Result<Config, WireError> {
  let name = r.str()?.to_string();
  let goal = r.str()?.to_string();
  let metric = r.str()?.to_string();
  let unit = r.str()?.to_string();
  let direction = r.choice("a direction", &[Direction::Lower, Direction::Higher])?;
  let secondary = get_strs(r)?;
  let scope = get_strs(r)?;
  let off_limits = get_strs(r)?;
  let max_iterations = r.optional(Reader::u32)?;
  Ok(Config {
    name,
    goal,
    metric,
    unit,
    direction,
    secondary,
    scope,
    off_limits,
    max_iterations,
  })
}

fn get_status(r: &mut Reader<'_>) -> Result<Status, WireError> {
  r.choice("a status", Status::ALL)
}

/// A metric: its sign, its digits (each a `Nat` below 10, at most 15 of
/// them: the core's canonical form), its scale.
fn get_metric(r: &mut Reader<'_>) -> Result<Metric, WireError> {
  let negative = r.bool()?;
  let count = r.count()?;
  if count > 15 {
    return Err(WireError::malformed("a metric of at most 15 digits"));
  }
  let mut digits: u64 = 0;
  for _ in 0..count {
    let d = r.nat()?;
    if d > 9 {
      return Err(WireError::malformed("a decimal digit"));
    }
    digits = digits * 10 + d;
  }
  let scale = r.u32()?;
  Ok(Metric {
    negative,
    digits,
    scale,
  })
}

fn get_row(r: &mut Reader<'_>) -> Result<RunRow, WireError> {
  let id = r.u32()?;
  let segment = r.u32()?;
  let status = r.optional(get_status)?;
  let abandoned = r.bool()?;
  let finished = r.bool()?;
  let metric = r.optional(get_metric)?;
  let metrics = r.list(|r| Ok((r.str()?.to_string(), get_metric(r)?)))?;
  let passed = r.bool()?;
  let flagged = r.bool()?;
  let description = r.str()?.to_string();
  Ok(RunRow {
    id,
    segment,
    status,
    abandoned,
    finished,
    metric,
    metrics,
    passed,
    flagged,
    description,
  })
}

fn get_snapshot(r: &mut Reader<'_>) -> Result<Snapshot, WireError> {
  let config = r.optional(get_config)?;
  let segment = r.u32()?;
  let mode = r.choice("a mode", &[Mode::On, Mode::Off])?;
  let runs = r.list(get_row)?;
  let pending = r.optional(Reader::u32)?;
  let baseline = r.optional(get_metric)?;
  let best = r.optional(get_metric)?;
  let logged_in_segment = r.u32()?;
  let confidence_tenths = r.optional(Reader::u32)?;
  Ok(Snapshot {
    config,
    segment,
    mode,
    runs,
    pending,
    baseline,
    best,
    logged_in_segment,
    confidence_tenths,
  })
}

#[cfg(test)]
#[path = "autoresearch_tests.rs"]
mod tests;
