use super::*;

/// Every decision comes from the compiled core.
#[test]
fn the_cron_decisions_come_from_the_compiled_core() {
  let every = Fact {
    status: Status::Active,
    plan: Plan::Every(600_000),
    next: Some(1_000),
    streak: 3,
  };
  let paused = Fact {
    status: Status::Paused,
    next: None,
    ..every
  };
  let done = Fact {
    status: Status::Completed,
    ..every
  };
  assert_eq!(
    (
      take(&every, false, 1_000, 1_000),
      cancel(&every),
      resume(&every, 9),
      (
        halt(&every, Halt::Pause),
        halt(&done, Halt::Stop),
        halt(&done, Halt::Delete)
      ),
      (edit(&paused, Some(5_000)), edit(&done, None)),
      make(7_000),
      (moves_aside(Reading::Read), moves_aside(Reading::Update)),
    ),
    (
      Took::Claim(Next::At(601_000)),
      Cut::Cut {
        status: Status::Cancelled,
        next: None,
      },
      Again::Resumed(Become {
        status: Status::Active,
        next: Next::At(600_009),
        streak: 0,
      }),
      (
        Cut::Cut {
          status: Status::Paused,
          next: None,
        },
        Cut::Same,
        Cut::Cut {
          status: Status::Cancelled,
          next: None,
        },
      ),
      (
        Edit::Edited {
          status: Status::Paused,
          next: None,
        },
        Edit::Locked,
      ),
      Made {
        status: Status::Active,
        next: 7_000,
        streak: 0,
      },
      (false, true),
    )
  );
}

/// The passes over a file come from the compiled core: a claim pass
/// rolls the job a claim record names and claims the other; a recovery
/// clears a dead owner's record, keeps a live one's and one it cannot
/// read, and interrupts the job it cleared; a finish step drops the
/// dispatch's record and counts the failed run of the job it names.
#[test]
fn the_cron_file_passes_come_from_the_compiled_core() {
  let every = Fact {
    status: Status::Active,
    plan: Plan::Every(600_000),
    next: Some(1_000),
    streak: 3,
  };
  let slots = [
    Slot {
      key: 0,
      fact: every,
    },
    Slot {
      key: 1,
      fact: every,
    },
  ];
  assert_eq!(
    (
      take_all(&slots, &[Some(1)], 1_000, 1_000),
      recover_all(
        &slots,
        &[
          Hold::Held {
            key: Some(0),
            who: Who::Theirs { dead: true },
          },
          Hold::Held {
            key: Some(1),
            who: Who::Theirs { dead: false },
          },
          Hold::Unheld,
        ],
      ),
      finish_all(
        &slots,
        &[
          Pin::Pinned {
            key: Some(0),
            hit: false,
          },
          Pin::Pinned {
            key: Some(1),
            hit: true,
          },
        ],
        true,
        true,
        5_000,
      ),
    ),
    (
      vec![
        Took::Claim(Next::At(601_000)),
        Took::Roll(Next::At(601_000))
      ],
      Swept {
        keep: vec![false, true, true],
        jobs: vec![
          Back::Interrupted {
            status: Status::Active,
            next: Some(1_000),
          },
          Back::Kept,
        ],
      },
      Closed {
        keep: vec![true, false],
        jobs: vec![
          Finished::Untouched,
          Finished::Ran(Become {
            status: Status::Active,
            next: Next::At(965_000),
            streak: 4,
          }),
        ],
      },
    )
  );
}

/// A recovery that clears the claim of an active one-shot (this
/// process's own, its pass unwound) fires it again: the core answers
/// `Refire`, and the claim record goes.
#[test]
fn a_recovered_one_shot_is_fired_again() {
  let once = Fact {
    status: Status::Active,
    plan: Plan::Once,
    next: None,
    streak: 0,
  };
  assert_eq!(
    recover_all(
      &[Slot { key: 0, fact: once }],
      &[Hold::Held {
        key: Some(0),
        who: Who::Mine { running: false },
      }],
    ),
    Swept {
      keep: vec![false],
      jobs: vec![Back::Refire],
    }
  );
}
