use super::*;

const OPEN: Facts = Facts {
  driven: false,
  queued: false,
  acted: true,
  funded: true,
  progress: Progress::Go { stalls: 1 },
  left: 3,
  reading: Reading::Left,
};

/// The facts cross the wire in the order the core reads them: a run
/// it may judge goes on with one step spent, asks while unread, and
/// yields for every fact that keeps it.
#[test]
fn the_core_reads_each_fact() {
  let steps = [
    OPEN,
    Facts {
      reading: Reading::Unread,
      ..OPEN
    },
    Facts {
      reading: Reading::Finished,
      ..OPEN
    },
    Facts {
      reading: Reading::Unjudged,
      ..OPEN
    },
    Facts {
      driven: true,
      ..OPEN
    },
    Facts {
      queued: true,
      ..OPEN
    },
    Facts {
      acted: false,
      ..OPEN
    },
    Facts {
      funded: false,
      ..OPEN
    },
    Facts {
      progress: Progress::Stop { stalls: 3 },
      ..OPEN
    },
    Facts { left: 0, ..OPEN },
    Facts {
      left: u64::MAX,
      ..OPEN
    },
  ]
  .map(|facts| step(facts).unwrap());
  assert_eq!(
    steps,
    [
      Step::Continue { left: 2 },
      Step::Ask,
      Step::Yield,
      Step::Yield,
      Step::Yield,
      Step::Yield,
      Step::Yield,
      Step::Yield,
      Step::Yield,
      Step::Yield,
      Step::Continue { left: NAT_MAX - 1 },
    ]
  );
}
