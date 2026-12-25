use super::verify::{write_slots, Actor, Label as VerifyLabel, Slot};
use crate::wire::{Reader, WireError, Writer, NAT_MAX};
use crate::{Entry, Error};

/// What the owner asks of a check (`St.Bar`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bar {
  /// A judge or the intent check: no code to break for it.
  Exempt,
  /// The owner waived the check's strength (`--strength 0`).
  Waived,
  /// The check must catch at least `pct` percent of the breaks.
  Needs { pct: u64 },
}

/// What the verifier measured for a check (`St.Mark`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
  Unmeasured,
  /// The breaks caught, run and planned on the state `at`.
  Measured {
    caught: u64,
    ran: u64,
    planned: u64,
    at: u64,
  },
}

/// One check: the owner's bar and the verifier's mark (`St.Gauge`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gauge {
  pub bar: Bar,
  pub mark: Mark,
}

/// The largest share the compiled core is asked, in percent. A check
/// catches at most the breaks that ran, so no share above 100 is ever met:
/// 101 decides as every one of them does.
pub const SHARE_MAX: u64 = 101;

/// The largest break count the compiled core is asked (12 digits; the
/// verifier runs at most 24 breaks). The core compares the share times the
/// breaks run with 100 times the breaks caught; `SHARE_MAX * COUNT_MAX`
/// stays below the 2^48-1 its numbers hold.
pub const COUNT_MAX: u64 = 999_999_999_999;

impl Mark {
  /// The mark as the compiled core reads it: the counts at most
  /// [`COUNT_MAX`], the state at most `NAT_MAX`.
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
  /// The gauge as the compiled core reads it and [`record`] answers it:
  /// the share at most [`SHARE_MAX`], the mark [`Mark::bounded`]. Every
  /// decision on it is the decision on the gauge itself.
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
      // `tag_of` answers a tag below 3: this is 2.
      _ => Bar::Needs { pct: reader.nat()? },
    };
    let mark = match reader.tag_of(2, "a mark")? {
      0 => Mark::Unmeasured,
      // `tag_of` answers a tag below 2: this is 1.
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

/// The strength of a check on a state (`St.Strength`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strength {
  /// Shown to catch at least the owner's share of the breaks.
  Strong,
  /// It caught less, or there was nothing to break.
  Weak,
  /// Not measured on this state, or the measurement was cut short.
  Unshown,
  /// Exempt or waived.
  Free,
}

/// The label of a result (`St.Label`): verify's four, and not certified.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Label {
  Verified,
  Failed,
  Unverified,
  /// Checks passed, unconfined; done certified.
  Passed,
  /// Every check confirmed, but not shown to catch broken code.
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

/// The verifier's step after verify ended a claim (`St.Step`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
  /// Break the code and run the check at `index` on the broken copies.
  Measure { index: u64 },
  /// End the claim with this label.
  End(Label),
}

/// The verifier's step after verify ended a claim with `ended` on the
/// state `now`: measure the next gauged check with no mark on `now`, or
/// end the claim with the label.
///
/// # Errors
///
/// A compiled-core failure or a malformed reply (an inconsistent build).
pub fn settle(ended: VerifyLabel, now: u64, gauges: &[Gauge]) -> Result<Step, Error> {
  let mut request = Writer::new();
  request.tag(0).tag(ended.tag()).nat(now.min(NAT_MAX));
  write_gauges(&mut request, gauges);
  Entry::Strength.query(&mut request, |reader| {
    Ok(match reader.tag_of(2, "a strength step")? {
      0 => Step::Measure {
        index: reader.nat()?,
      },
      // `tag_of` answers a tag below 2: this is 1.
      _ => Step::End(Label::read(reader)?),
    })
  })
}

/// The label of a result whose verify label is `label` on the state `now`.
///
/// # Errors
///
/// A compiled-core failure or a malformed reply (an inconsistent build).
pub fn label(label: VerifyLabel, now: u64, gauges: &[Gauge]) -> Result<Label, Error> {
  let mut request = Writer::new();
  request.tag(1).tag(label.tag()).nat(now.min(NAT_MAX));
  write_gauges(&mut request, gauges);
  Entry::Strength.query(&mut request, Label::read)
}

/// The exit code of a headless run whose own code is `base`: verify's, and
/// 3 instead of 0 when every check (one or more) is confirmed on `now`
/// but done is not certified.
///
/// # Errors
///
/// A compiled-core failure or a malformed reply (an inconsistent build).
pub fn exit(base: u64, now: u64, slots: &[Slot], gauges: &[Gauge]) -> Result<u64, Error> {
  let mut request = Writer::new();
  request.tag(2).nat(base.min(NAT_MAX)).nat(now.min(NAT_MAX));
  write_slots(&mut request, slots);
  write_gauges(&mut request, gauges);
  Entry::Strength.query(&mut request, crate::wire::read_nat)
}

/// Record `mark` for check `index` as `who`: whether it is admitted (only
/// the verifier, only for a check that exists), and the gauges after it.
///
/// # Errors
///
/// A compiled-core failure or a malformed reply (an inconsistent build).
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

/// The strength of `gauge` on the state `now`.
///
/// # Errors
///
/// A compiled-core failure or a malformed reply (an inconsistent build).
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
