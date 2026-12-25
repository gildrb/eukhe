use super::strength::{write_gauges, Gauge, Label};
use super::verify::{write_slots, Label as VerifyLabel, Slot};
use crate::wire::{Writer, NAT_MAX};
use crate::{Entry, Error};

/// How one attack ended (`At.Outcome`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
  /// The checks let the wrong code through.
  Survived,
  /// The checks, the witness or the judge stopped it.
  Clean,
  /// It did not run.
  Unrun,
}

impl Outcome {
  fn tag(self) -> u32 {
    self as u32
  }
}

/// What running one attack showed (`At.Run`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
  /// It ran at all.
  pub ran: bool,
  /// Its wrong code passed every gauged check.
  pub passes: bool,
  /// The witness's output on it differs from the required output.
  pub differs: bool,
  /// The judge's verdict on the required output; `None`: no verdict.
  pub agrees: Option<bool>,
}

fn write_outcomes(request: &mut Writer, outcomes: &[Outcome]) {
  request.list(outcomes, |w, outcome| {
    w.tag(outcome.tag());
  });
}

/// How an attack that showed `run` ended.
///
/// # Errors
///
/// A compiled-core failure or a malformed reply (an inconsistent build).
pub fn outcome(run: Run) -> Result<Outcome, Error> {
  let mut request = Writer::new();
  request
    .tag(0)
    .bool(run.ran)
    .bool(run.passes)
    .bool(run.differs)
    .optional(run.agrees, Writer::bool);
  Entry::Attack.query(&mut request, |reader| {
    reader.choice(
      "an attack outcome",
      &[Outcome::Survived, Outcome::Clean, Outcome::Unrun],
    )
  })
}

/// The label of a result whose verify label is `label` on the state `now`,
/// with the outcomes of the attacks made on `now`.
///
/// # Errors
///
/// A compiled-core failure or a malformed reply (an inconsistent build).
pub fn label(
  label: VerifyLabel,
  now: u64,
  gauges: &[Gauge],
  outcomes: &[Outcome],
) -> Result<Label, Error> {
  let mut request = Writer::new();
  request.tag(1).tag(label.tag()).nat(now.min(NAT_MAX));
  write_gauges(&mut request, gauges);
  write_outcomes(&mut request, outcomes);
  Entry::Attack.query(&mut request, Label::read)
}

/// The exit code of a headless run whose own code is `base`, with the
/// outcomes of the attacks made on `now`.
///
/// # Errors
///
/// A compiled-core failure or a malformed reply (an inconsistent build).
pub fn exit(
  base: u64,
  now: u64,
  slots: &[Slot],
  gauges: &[Gauge],
  outcomes: &[Outcome],
) -> Result<u64, Error> {
  let mut request = Writer::new();
  request.tag(2).nat(base.min(NAT_MAX)).nat(now.min(NAT_MAX));
  write_slots(&mut request, slots);
  write_gauges(&mut request, gauges);
  write_outcomes(&mut request, outcomes);
  Entry::Attack.query(&mut request, crate::wire::read_nat)
}

#[cfg(test)]
#[path = "attack_tests.rs"]
mod tests;
