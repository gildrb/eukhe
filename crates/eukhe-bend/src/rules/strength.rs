use super::verify::{write_slots, Actor, Label as VerifyLabel, Slot};
use crate::wire::{Reader, WireError, Writer, NAT_MAX};
use crate::{Entry, Error};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bar {
  Exempt,
  Waived,
  Needs { pct: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
  Unmeasured,
  Measured {
    caught: u64,
    ran: u64,
    planned: u64,
    at: u64,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gauge {
  pub bar: Bar,
  pub mark: Mark,
}

pub const SHARE_MAX: u64 = 101;

pub const COUNT_MAX: u64 = 999_999_999_999;

impl Mark {
  #[must_use]
  pub fn bounded(self) -> Self {
    match self {
      Mark::Unmeasured => Mark::Unmeasured,
      Mark::Measured {
        caught,
        ran,
        planned,
        at,
      } => Mark::Measured {
        caught: caught.min(COUNT_MAX),
        ran: ran.min(COUNT_MAX),
        planned: planned.min(COUNT_MAX),
        at: at.min(NAT_MAX),
      },
    }
  }

  fn write(self, request: &mut Writer) {
    match self.bounded() {
      Mark::Unmeasured => request.tag(0),
      Mark::Measured {
        caught,
        ran,
        planned,
        at,
      } => request.tag(1).nat(caught).nat(ran).nat(planned).nat(at),
    };
  }
}

impl Gauge {
  #[must_use]
  pub fn bounded(self) -> Self {
    Gauge {
      bar: match self.bar {
        Bar::Needs { pct } => Bar::Needs {
          pct: pct.min(SHARE_MAX),
        },
        bar => bar,
      },
      mark: self.mark.bounded(),
    }
  }

  pub(super) fn write(self, request: &mut Writer) {
    match self.bar {
      Bar::Exempt => request.tag(0),
      Bar::Waived => request.tag(1),
      Bar::Needs { pct } => request.tag(2).nat(pct.min(SHARE_MAX)),
    };
    self.mark.write(request);
  }

  fn read(reader: &mut Reader<'_>) -> Result<Self, WireError> {
    let bar = match reader.tag_of(3, "a bar")? {
      0 => Bar::Exempt,
      1 => Bar::Waived,
      _ => Bar::Needs { pct: reader.nat()? },
    };
    let mark = match reader.tag_of(2, "a mark")? {
      0 => Mark::Unmeasured,
      _ => Mark::Measured {
        caught: reader.nat()?,
        ran: reader.nat()?,
        planned: reader.nat()?,
        at: reader.nat()?,
      },
    };
    Ok(Gauge { bar, mark })
  }
}

pub(super) fn write_gauges(request: &mut Writer, gauges: &[Gauge]) {
  request.list(gauges, |w, gauge| {
    gauge.write(w);
  });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strength {
  Strong,
  Weak,
  Unshown,
  Free,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Label {
  Verified,
  Failed,
  Unverified,
  Passed,
  Uncertified,
}

impl Label {
  pub(super) fn read(reader: &mut Reader<'_>) -> Result<Self, WireError> {
    reader.choice(
      "a label",
      &[
        Self::Verified,
        Self::Failed,
        Self::Unverified,
        Self::Passed,
        Self::Uncertified,
      ],
    )
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
  Measure { index: u64 },
  End(Label),
}

/// # Errors
pub fn settle(ended: VerifyLabel, now: u64, gauges: &[Gauge]) -> Result<Step, Error> {
  let mut request = Writer::new();
  request.tag(0).tag(ended.tag()).nat(now.min(NAT_MAX));
  write_gauges(&mut request, gauges);
  Entry::Strength.query(&mut request, |reader| {
    Ok(match reader.tag_of(2, "a strength step")? {
      0 => Step::Measure {
        index: reader.nat()?,
      },
      _ => Step::End(Label::read(reader)?),
    })
  })
}

/// # Errors
pub fn label(label: VerifyLabel, now: u64, gauges: &[Gauge]) -> Result<Label, Error> {
  let mut request = Writer::new();
  request.tag(1).tag(label.tag()).nat(now.min(NAT_MAX));
  write_gauges(&mut request, gauges);
  Entry::Strength.query(&mut request, Label::read)
}

/// # Errors
pub fn exit(base: u64, now: u64, slots: &[Slot], gauges: &[Gauge]) -> Result<u64, Error> {
  let mut request = Writer::new();
  request.tag(2).nat(base.min(NAT_MAX)).nat(now.min(NAT_MAX));
  write_slots(&mut request, slots);
  write_gauges(&mut request, gauges);
  Entry::Strength.query(&mut request, crate::wire::read_nat)
}

/// # Errors
pub fn record(
  who: Actor,
  index: u64,
  mark: Mark,
  gauges: &[Gauge],
) -> Result<(bool, Vec<Gauge>), Error> {
  let mut request = Writer::new();
  request.tag(3).tag(who.tag()).nat(index.min(NAT_MAX));
  mark.write(&mut request);
  write_gauges(&mut request, gauges);
  Entry::Strength.query(&mut request, |reader| {
    let admitted = reader.bool()?;
    let after = reader.list(Gauge::read)?;
    Ok((admitted, after))
  })
}

/// # Errors
pub fn strength(now: u64, gauge: Gauge) -> Result<Strength, Error> {
  let mut request = Writer::new();
  request.tag(4).nat(now.min(NAT_MAX));
  gauge.write(&mut request);
  Entry::Strength.query(&mut request, |reader| {
    reader.choice(
      "a strength",
      &[
        Strength::Strong,
        Strength::Weak,
        Strength::Unshown,
        Strength::Free,
      ],
    )
  })
}

#[cfg(test)]
#[path = "strength_tests.rs"]
mod tests;
