use super::*;

const CALM: Signals = Signals {
  cancelled: false,
  late: false,
};

/// The anchors of `wait_any_example`: a wait-any takes the first ready
/// target past a gone one; a named wait takes a gone one; nothing
/// running is refused; the cancel wins over the cap.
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

/// A watched job's result is kept for the wait and taken once; an
/// unwatched one goes to the notice; the last watcher leaving hands a
/// kept result to the notice.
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

/// The cap is 30 minutes; a shorter ask stands.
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

/// A Watch at the largest count the wire carries saturates there: the
/// core's reply stays a wire Nat that Rust reads back.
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
