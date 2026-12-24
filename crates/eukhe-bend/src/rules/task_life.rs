use crate::wire::{Reader, WireError, Writer};
use crate::{Entry, Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
  FailFast,
  AllSettled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
  Completed,
  Failed,
  Aborted,
  Orphaned,
  Faulted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Outcome {
  pub status: Status,
  pub payload: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
  Pending { checkpoint: u64 },
  Running { checkpoint: u64 },
  Waiting { checkpoint: u64, policy: Policy },
  Completing { outcome: Outcome },
  Terminal { outcome: Outcome },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
  Running { checkpoint: u64 },
  Waiting { checkpoint: u64, policy: Policy },
  Ended { outcome: Outcome },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
  Reserve,
  Commit { next: Next, owned_live: bool },
  Requeue,
  Settle { outcome: Outcome, owned_live: bool },
  Finalize { owned_live: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
  Ended,
  Held,
  NotRunning,
  NotHeld,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Resumed {
  pub state: State,
  pub check_fail_fast: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Member {
  pub live: bool,
  pub failed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Join {
  pub ready: bool,
  pub abort: Vec<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
  Clear,
  Restart,
  Request,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
  pub live: bool,
  pub background: bool,
  pub mark: Mark,
}

fn put_policy(request: &mut Writer, policy: Policy) {
  request.tag(policy as u32);
}

fn get_policy(reply: &mut Reader<'_>) -> Result<Policy, WireError> {
  reply.choice("a policy", &[Policy::FailFast, Policy::AllSettled])
}

fn put_outcome(request: &mut Writer, outcome: Outcome) {
  request.tag(outcome.status as u32).nat(outcome.payload);
}

fn get_outcome(reply: &mut Reader<'_>) -> Result<Outcome, WireError> {
  let status = reply.choice(
    "an outcome",
    &[
      Status::Completed,
      Status::Failed,
      Status::Aborted,
      Status::Orphaned,
      Status::Faulted,
    ],
  )?;
  Ok(Outcome {
    status,
    payload: reply.nat()?,
  })
}

fn put_state(request: &mut Writer, state: State) {
  match state {
    State::Pending { checkpoint } => {
      request.tag(0).nat(checkpoint);
    }
    State::Running { checkpoint } => {
      request.tag(1).nat(checkpoint);
    }
    State::Waiting { checkpoint, policy } => {
      request.tag(2).nat(checkpoint);
      put_policy(request, policy);
    }
    State::Completing { outcome } => {
      request.tag(3);
      put_outcome(request, outcome);
    }
    State::Terminal { outcome } => {
      request.tag(4);
      put_outcome(request, outcome);
    }
  }
}

fn get_state(reply: &mut Reader<'_>) -> Result<State, WireError> {
  Ok(match reply.tag_of(5, "a task state")? {
    0 => State::Pending {
      checkpoint: reply.nat()?,
    },
    1 => State::Running {
      checkpoint: reply.nat()?,
    },
    2 => State::Waiting {
      checkpoint: reply.nat()?,
      policy: get_policy(reply)?,
    },
    3 => State::Completing {
      outcome: get_outcome(reply)?,
    },
    _ => State::Terminal {
      outcome: get_outcome(reply)?,
    },
  })
}

fn put_event(request: &mut Writer, event: Event) {
  match event {
    Event::Reserve => {
      request.tag(0);
    }
    Event::Commit { next, owned_live } => {
      request.tag(1);
      match next {
        Next::Running { checkpoint } => {
          request.tag(0).nat(checkpoint);
        }
        Next::Waiting { checkpoint, policy } => {
          request.tag(1).nat(checkpoint);
          put_policy(request, policy);
        }
        Next::Ended { outcome } => {
          request.tag(2);
          put_outcome(request, outcome);
        }
      }
      request.bool(owned_live);
    }
    Event::Requeue => {
      request.tag(2);
    }
    Event::Settle {
      outcome,
      owned_live,
    } => {
      request.tag(3);
      put_outcome(request, outcome);
      request.bool(owned_live);
    }
    Event::Finalize { owned_live } => {
      request.tag(4).bool(owned_live);
    }
  }
}

fn put_mark(request: &mut Writer, mark: Mark) {
  request.tag(mark as u32);
}

fn get_mark(reply: &mut Reader<'_>) -> Result<Mark, WireError> {
  reply.choice("a mark", &[Mark::Clear, Mark::Restart, Mark::Request])
}

/// # Errors
pub fn step(state: State, event: Event) -> Result<Result<State, Refusal>, Error> {
  let mut request = Writer::new();
  request.tag(0);
  put_state(&mut request, state);
  put_event(&mut request, event);
  Entry::TaskLife.query(&mut request, |reply| {
    Ok(match reply.tag_of(2, "a step")? {
      0 => Err(reply.choice(
        "a refusal",
        &[
          Refusal::Ended,
          Refusal::Held,
          Refusal::NotRunning,
          Refusal::NotHeld,
        ],
      )?),
      _ => Ok(get_state(reply)?),
    })
  })
}

/// # Errors
pub fn resume(state: State) -> Result<Resumed, Error> {
  let mut request = Writer::new();
  request.tag(1);
  put_state(&mut request, state);
  Entry::TaskLife.query(&mut request, |reply| {
    Ok(Resumed {
      state: get_state(reply)?,
      check_fail_fast: reply.bool()?,
    })
  })
}

/// # Errors
pub fn join(policy: Policy, members: &[Member]) -> Result<Join, Error> {
  let mut request = Writer::new();
  request.tag(2);
  put_policy(&mut request, policy);
  request.list(members, |w, member| {
    w.bool(member.live);
  });
  request.list(members, |w, member| {
    w.bool(member.failed);
  });
  Entry::TaskLife.query(&mut request, |reply| {
    Ok(Join {
      ready: reply.bool()?,
      abort: reply.list(Reader::bool)?,
    })
  })
}

/// # Errors
pub fn merge(mark: Mark, by: Mark) -> Result<Mark, Error> {
  let mut request = Writer::new();
  request.tag(3);
  put_mark(&mut request, mark);
  put_mark(&mut request, by);
  Entry::TaskLife.query(&mut request, get_mark)
}

/// # Errors
pub fn cascade(state: State, mark: Mark, rows: &[Row]) -> Result<Vec<Mark>, Error> {
  let mut request = Writer::new();
  request.tag(4);
  put_state(&mut request, state);
  put_mark(&mut request, mark);
  request.list(rows, |w, row| {
    w.bool(row.live).bool(row.background);
    put_mark(w, row.mark);
  });
  Entry::TaskLife.query(&mut request, |reply| reply.list(get_mark))
}

#[cfg(test)]
mod tests {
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
}
