use crate::wire::{Writer, NAT_MAX};
use crate::Entry;

/// A target of a wait, as the host finds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
  /// It still runs.
  Running,
  /// It settled; its result reached no one yet.
  Ready,
  /// It settled and its result was delivered.
  Gone,
}

/// Whether the caller named the targets of its wait.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Targets {
  /// `jobs.wait()`: every running piece of work.
  Any,
  /// The caller named them: a gone one is taken too.
  Named,
}

/// What one poll of a wait found besides its targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Signals {
  /// The user's cancel fired.
  pub cancelled: bool,
  /// The wait's length passed.
  pub late: bool,
}

/// What one poll decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
  /// Keep waiting.
  Wait,
  /// The wait ends with the target at this index.
  Take(usize),
  /// Refused: nothing runs and nothing is ready.
  Nothing,
  /// The wait's length passed with nothing settled.
  Capped,
  /// The user's cancel ended it.
  Cancelled,
}

/// Where a job's result is in its delivery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
  /// The job runs.
  Live,
  /// Settled, held for a wait.
  Kept,
  /// Settled and delivered.
  Sent,
}

/// What happens to a job's delivery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
  /// A wait starts watching it.
  Watch,
  /// A wait stops watching it.
  Unwatch,
  /// The job settles.
  Settles,
  /// A wait takes its result.
  Taken,
}

/// Whether the session has a wake path (the job-settled notice).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
  Notice,
  None,
}

/// One job's delivery: how many waits watch it, and its phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Delivery {
  pub watchers: u64,
  pub phase: Phase,
}

impl Delivery {
  /// A job before any event: running, watched by no wait.
  pub const FRESH: Delivery = Delivery {
    watchers: 0,
    phase: Phase::Live,
  };
}

/// A delivery step's answer: the delivery after it, and whether the step
/// delivered the result (to the notice for a settle or an unwatch, to the
/// wait for a take).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stepped {
  pub delivery: Delivery,
  pub delivered: bool,
}

/// One poll of a wait over `targets`, from the compiled core.
#[must_use]
pub fn poll(named: Targets, signals: Signals, targets: &[Target]) -> Pick {
  let mut request = Writer::new();
  request
    .tag(0)
    .bool(named == Targets::Named)
    .bool(signals.cancelled)
    .bool(signals.late)
    .count(targets.len());
  for target in targets {
    request.nat(*target as u64);
  }
  Entry::WaitAny.evaluate(&mut request, |reader| {
    Ok(match reader.tag_of(5, "a wait poll")? {
      0 => Pick::Wait,
      1 => Pick::Take(reader.count()?),
      2 => Pick::Nothing,
      3 => Pick::Capped,
      // `tag_of` answers a tag below 5: this is 4.
      _ => Pick::Cancelled,
    })
  })
}

/// One event of a job's delivery, from the compiled core.
#[must_use]
pub fn step(wake: Wake, delivery: Delivery, event: Event) -> Stepped {
  let most = match event {
    Event::Watch => NAT_MAX - 1,
    Event::Unwatch | Event::Settles | Event::Taken => NAT_MAX,
  };
  let mut request = Writer::new();
  request
    .tag(1)
    .bool(wake == Wake::Notice)
    .nat(delivery.watchers.min(most))
    .nat(delivery.phase as u64)
    .nat(event as u64);
  Entry::WaitAny.evaluate(&mut request, |reader| {
    let watchers = reader.nat()?;
    let phase = reader.choice("a delivery phase", &[Phase::Live, Phase::Kept, Phase::Sent])?;
    Ok(Stepped {
      delivery: Delivery { watchers, phase },
      delivered: reader.tag_of(2, "a delivery count")? == 1,
    })
  })
}

/// How long a wait lasts, in seconds: `asked` (`None`: the cap) at most
/// the cap of 30 minutes, from the compiled core.
#[must_use]
pub fn timeout_secs(asked: Option<u64>) -> u64 {
  let mut request = Writer::new();
  request.tag(2);
  request.optional(asked.map(|secs| secs.min(NAT_MAX)), Writer::nat);
  Entry::WaitAny.evaluate(&mut request, crate::wire::read_nat)
}

#[cfg(test)]
#[path = "wait_any_tests.rs"]
mod tests;
