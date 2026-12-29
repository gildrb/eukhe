use super::{
  cascade, join, merge, resume, step, Event, Join, Mark, Member, Next, Outcome, Policy, Refusal,
  Resumed, Row, State, Status,
};

const DONE: Outcome = Outcome {
  status: Status::Completed,
  payload: 9,
};

#[test]
fn the_codec_carries_each_transition_through_the_core() {
  assert_eq!(
    [
      step(State::Pending { checkpoint: 7 }, Event::Reserve).unwrap(),
      step(
        State::Running { checkpoint: 7 },
        Event::Commit {
          next: Next::Ended { outcome: DONE },
          owned_live: true
        }
      )
      .unwrap(),
      step(
        State::Running { checkpoint: 7 },
        Event::Commit {
          next: Next::Waiting {
            checkpoint: 8,
            policy: Policy::AllSettled
          },
          owned_live: false
        }
      )
      .unwrap(),
      step(
        State::Completing { outcome: DONE },
        Event::Finalize { owned_live: false }
      )
      .unwrap(),
      step(State::Terminal { outcome: DONE }, Event::Requeue).unwrap(),
      step(
        State::Waiting {
          checkpoint: 7,
          policy: Policy::FailFast
        },
        Event::Requeue
      )
      .unwrap(),
    ],
    [
      Ok(State::Running { checkpoint: 7 }),
      Ok(State::Completing { outcome: DONE }),
      Ok(State::Waiting {
        checkpoint: 8,
        policy: Policy::AllSettled
      }),
      Ok(State::Terminal { outcome: DONE }),
      Err(Refusal::Ended),
      Err(Refusal::NotRunning),
    ]
  );
}

#[test]
fn the_codec_carries_resume_join_and_marks_through_the_core() {
  assert_eq!(
    resume(State::Waiting {
      checkpoint: 3,
      policy: Policy::FailFast
    })
    .unwrap(),
    Resumed {
      state: State::Waiting {
        checkpoint: 3,
        policy: Policy::FailFast
      },
      check_fail_fast: true
    }
  );
  let member = |live, failed| Member { live, failed };
  assert_eq!(
    join(
      Policy::FailFast,
      &[member(true, false), member(false, true), member(true, true)]
    )
    .unwrap(),
    Join {
      ready: false,
      abort: vec![true, false, false]
    }
  );
  assert_eq!(merge(Mark::Request, Mark::Restart).unwrap(), Mark::Request);
  let failed = Outcome {
    status: Status::Failed,
    payload: 0,
  };
  let row = |live, background, mark| Row {
    live,
    background,
    mark,
  };
  assert_eq!(
    cascade(
      State::Completing { outcome: failed },
      Mark::Restart,
      &[
        row(true, false, Mark::Clear),
        row(false, false, Mark::Clear),
        row(true, true, Mark::Clear),
        row(true, false, Mark::Restart),
      ]
    )
    .unwrap(),
    [Mark::Request, Mark::Clear, Mark::Clear, Mark::Request]
  );
}
