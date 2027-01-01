use eukhe_types::acceptance::AttackOutcome;

use super::strength::{write_gauges, Gauge, Label};
use super::verify::{write_slots, Label as VerifyLabel, Slot};
use crate::wire::{WireError, Writer, NAT_MAX};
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

#[derive(Debug, PartialEq, Eq)]
pub enum Run {
  Caught,
  Matched,
  CurrentMismatch { agrees: Option<bool> },
  ReplacementMismatch { agrees: Option<bool> },
}

fn write_outcomes(request: &mut Writer, outcomes: &[Outcome]) {
  request.list(outcomes, |w, outcome| {
    w.tag(outcome.tag());
  });
}

impl TryFrom<Run> for AttackOutcome {
  type Error = Error;

  fn try_from(run: Run) -> Result<Self, Error> {
    let mut request = Writer::new();
    let (tag, passes, differs, agrees) = match run {
      Run::Caught => (0, false, false, None),
      Run::Matched => (0, true, false, None),
      Run::CurrentMismatch { agrees } => (3, false, false, agrees),
      Run::ReplacementMismatch { agrees } => (0, true, true, agrees),
    };
    request
      .tag(tag)
      .bool(true)
      .bool(passes)
      .bool(differs)
      .optional(agrees, Writer::bool);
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
}

/// # Errors
pub fn label(
  label: VerifyLabel,
  now: u64,
  gauges: &[Gauge],
  outcomes: &[Outcome],
) -> Result<Label, Error> {
  if now > NAT_MAX {
    return Err(WireError::NatTooLarge(now).into());
  }
  let mut request = Writer::new();
  request.tag(1).tag(label.tag()).nat(now);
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
  for value in [base, now] {
    if value > NAT_MAX {
      return Err(WireError::NatTooLarge(value).into());
    }
  }
  let mut request = Writer::new();
  request.tag(2).nat(base).nat(now);
  write_slots(&mut request, slots);
  write_gauges(&mut request, gauges);
  write_outcomes(&mut request, outcomes);
  Entry::Attack.query(&mut request, crate::wire::read_nat)
}

#[cfg(test)]
#[path = "attack_tests.rs"]
mod tests;
