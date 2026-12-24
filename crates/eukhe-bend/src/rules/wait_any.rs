use crate::wire::{Writer, NAT_MAX};
use crate::Entry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
  Running,
  Ready,
  Gone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Targets {
  Any,
  Named,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Signals {
  pub cancelled: bool,
  pub late: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
  Wait,
  Take(usize),
  Nothing,
  Capped,
  Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
  Live,
  Kept,
  Sent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
  Watch,
  Unwatch,
  Settles,
  Taken,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
  Notice,
  None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Delivery {
  pub watchers: u64,
  pub phase: Phase,
}

impl Delivery {
  pub const FRESH: Delivery = Delivery {
    watchers: 0,
    phase: Phase::Live,
  };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stepped {
  pub delivery: Delivery,
  pub delivered: bool,
}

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
      _ => Pick::Cancelled,
    })
  })
}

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

#[must_use]
pub fn timeout_secs(asked: Option<u64>) -> u64 {
  let mut request = Writer::new();
  request.tag(2);
  request.optional(asked.map(|secs| secs.min(NAT_MAX)), Writer::nat);
  Entry::WaitAny.evaluate(&mut request, crate::wire::read_nat)
}

#[cfg(test)]
mod tests {
  use super::*;

  const CALM: Signals = Signals {
    cancelled: false,
    late: false,
  };

  #[test]
  fn the_core_polls_waits() {
    let both = Signals {
      cancelled: true,
      late: true,
    };
    assert_eq!(
      [
        poll(
          Targets::Any,
          CALM,
          &[Target::Running, Target::Gone, Target::Ready]
        ),
        poll(Targets::Named, CALM, &[Target::Running, Target::Gone]),
        poll(Targets::Any, both, &[Target::Gone]),
        poll(Targets::Any, both, &[Target::Running]),
        poll(
          Targets::Any,
          Signals {
            cancelled: false,
            late: true
          },
          &[Target::Running]
        ),
        poll(Targets::Any, CALM, &[Target::Running]),
      ],
      [
        Pick::Take(2),
        Pick::Take(1),
        Pick::Nothing,
        Pick::Cancelled,
        Pick::Capped,
        Pick::Wait,
      ]
    );
  }

  #[test]
  fn the_core_routes_each_result_once() {
    let watched = step(Wake::Notice, Delivery::FRESH, Event::Watch).delivery;
    let kept = step(Wake::Notice, watched, Event::Settles);
    let taken = step(Wake::Notice, kept.delivery, Event::Taken);
    assert_eq!(
      [
        step(Wake::Notice, Delivery::FRESH, Event::Settles),
        kept,
        taken,
        step(Wake::Notice, taken.delivery, Event::Taken),
        step(Wake::Notice, kept.delivery, Event::Unwatch),
        step(Wake::None, Delivery::FRESH, Event::Settles),
      ],
      [
        Stepped {
          delivery: Delivery {
            watchers: 0,
            phase: Phase::Sent
          },
          delivered: true
        },
        Stepped {
          delivery: Delivery {
            watchers: 1,
            phase: Phase::Kept
          },
          delivered: false
        },
        Stepped {
          delivery: Delivery {
            watchers: 1,
            phase: Phase::Sent
          },
          delivered: true
        },
        Stepped {
          delivery: Delivery {
            watchers: 1,
            phase: Phase::Sent
          },
          delivered: false
        },
        Stepped {
          delivery: Delivery {
            watchers: 0,
            phase: Phase::Sent
          },
          delivered: true
        },
        Stepped {
          delivery: Delivery {
            watchers: 0,
            phase: Phase::Kept
          },
          delivered: false
        },
      ]
    );
  }

  #[test]
  fn the_core_caps_waits() {
    assert_eq!(
      [
        timeout_secs(None),
        timeout_secs(Some(45)),
        timeout_secs(Some(3600))
      ],
      [1800, 45, 1800]
    );
  }

  #[test]
  fn a_watch_at_the_largest_count_saturates() {
    let most = Delivery {
      watchers: NAT_MAX,
      phase: Phase::Live,
    };
    assert_eq!(
      step(Wake::Notice, most, Event::Watch),
      Stepped {
        delivery: most,
        delivered: false
      }
    );
  }
}
