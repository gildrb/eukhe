use eukhe_types::acceptance::AttackOutcome;

use super::strength::{write_gauges, Gauge, Label};
use super::verify::{write_slots, Label as VerifyLabel, Slot};
use crate::wire::{Writer, NAT_MAX};
use crate::{Entry, Error};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
  Survived,
  Clean,
  Unrun,
}

impl Outcome {
  fn tag(self) -> u32 {
    self as u32
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
  pub ran: bool,
  pub passes: bool,
  pub differs: bool,
  pub agrees: Option<bool>,
}

fn write_outcomes(request: &mut Writer, outcomes: &[Outcome]) {
  request.list(outcomes, |w, outcome| {
    w.tag(outcome.tag());
  });
}

/// # Errors
pub fn outcome(run: Run, actual_differs: bool) -> Result<AttackOutcome, Error> {
  let mut request = Writer::new();
  request
    .tag(if actual_differs { 3 } else { 0 })
    .bool(run.ran)
    .bool(run.passes)
    .bool(run.differs)
    .optional(run.agrees, Writer::bool);
  Entry::Attack.query(&mut request, |reader| {
    reader.choice(
      "an attack outcome",
      &[
        AttackOutcome::Survived,
        AttackOutcome::Clean,
        AttackOutcome::Unrun,
        AttackOutcome::Fails,
      ],
    )
  })
}

/// # Errors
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

/// # Errors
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
