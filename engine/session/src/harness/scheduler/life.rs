use eukhe_bend::rules::task_life::{
  self as life, Event, Mark, Member, Next, Outcome, Refusal, Row,
};
use eukhe_bend::{expect_core, Entry};
use eukhe_chord::json::JsonValue;

use super::runtime::status_name;
use crate::session::{SessionError, SessionResult};
use crate::types::{AnyTaskRecord, JoinPolicy, TaskAbortReason, TaskOutcome, TaskState};

const CURRENT: u64 = 0;
const GIVEN: u64 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OwnedWork {
  Live,
  Gone,
}

#[derive(Debug, PartialEq)]
pub(super) struct Resumed {
  pub(super) state: TaskState,
  pub(super) check_fail_fast: bool,
}

enum Given<'a> {
  Nothing,
  Next(&'a TaskState),
  Outcome(&'a TaskOutcome),
}

fn policy(policy: JoinPolicy) -> life::Policy {
  [life::Policy::FailFast, life::Policy::AllSettled][policy as usize]
}

fn outcome(outcome: &TaskOutcome, payload: u64) -> Outcome {
  let status = [
    life::Status::Completed,
    life::Status::Failed,
    life::Status::Aborted,
    life::Status::Orphaned,
    life::Status::Faulted,
  ][outcome.status() as usize];
  Outcome { status, payload }
}

fn model(state: &TaskState, handle: u64) -> life::State {
  match state {
    TaskState::Pending { .. } => life::State::Pending { checkpoint: handle },
    TaskState::Running { .. } => life::State::Running { checkpoint: handle },
    TaskState::Waiting { policy: p, .. } => life::State::Waiting {
      checkpoint: handle,
      policy: policy(*p),
    },
    TaskState::Completing { outcome: o } => life::State::Completing {
      outcome: outcome(o, handle),
    },
    TaskState::Terminal { outcome: o } => life::State::Terminal {
      outcome: outcome(o, handle),
    },
  }
}

fn unknown(handle: u64) -> SessionError {
  SessionError::error(format!(
    "task_life: the core answered a payload handle {handle} it was not given"
  ))
}

fn source<'a>(
  handle: u64,
  current: &'a TaskState,
  given: &Given<'a>,
) -> SessionResult<&'a TaskState> {
  match (handle, given) {
    (CURRENT, _) => Ok(current),
    (GIVEN, Given::Next(next)) => Ok(next),
    (_, Given::Nothing | Given::Next(_) | Given::Outcome(_)) => Err(unknown(handle)),
  }
}

fn checkpoint(handle: u64, current: &TaskState, given: &Given<'_>) -> SessionResult<JsonValue> {
  source(handle, current, given)?
    .checkpoint()
    .cloned()
    .ok_or_else(|| unknown(handle))
}

fn held(handle: u64, current: &TaskState, given: &Given<'_>) -> SessionResult<TaskOutcome> {
  if let (GIVEN, Given::Outcome(outcome)) = (handle, given) {
    return Ok((*outcome).clone());
  }
  source(handle, current, given)?
    .outcome()
    .cloned()
    .ok_or_else(|| unknown(handle))
}

fn realize(state: life::State, current: &TaskState, given: &Given<'_>) -> SessionResult<TaskState> {
  Ok(match state {
    life::State::Pending { checkpoint: c } => TaskState::Pending {
      checkpoint: checkpoint(c, current, given)?,
    },
    life::State::Running { checkpoint: c } => TaskState::Running {
      checkpoint: checkpoint(c, current, given)?,
    },
    life::State::Waiting {
      checkpoint: c,
      policy: p,
    } => {
      let TaskState::Waiting { checkpoint, on, .. } = source(c, current, given)? else {
        return Err(unknown(c));
      };
      TaskState::Waiting {
        checkpoint: checkpoint.clone(),
        on: on.clone(),
        policy: [JoinPolicy::FailFast, JoinPolicy::AllSettled][p as usize],
      }
    }
    life::State::Completing { outcome: o } => TaskState::Completing {
      outcome: held(o.payload, current, given)?,
    },
    life::State::Terminal { outcome: o } => TaskState::Terminal {
      outcome: held(o.payload, current, given)?,
    },
  })
}

fn step(record: &AnyTaskRecord, event: Event, given: &Given<'_>) -> SessionResult<TaskState> {
  let stepped = expect_core(
    Entry::TaskLife,
    life::step(model(&record.state, CURRENT), event),
  );
  let id = record.id;
  stepped
    .map_err(|refusal| {
      SessionError::error(match refusal {
        Refusal::Ended => format!("Task {id} is terminal"),
        Refusal::Held => format!("Task {id} is completing"),
        Refusal::NotRunning => format!("Task {id} is not running"),
        Refusal::NotHeld => format!("Task {id} holds no outcome"),
      })
    })
    .and_then(|state| realize(state, &record.state, given))
}

impl OwnedWork {
  fn is_live(self) -> bool {
    self == Self::Live
  }
}

/// # Errors
pub(super) fn reserve(record: &AnyTaskRecord) -> SessionResult<TaskState> {
  step(record, Event::Reserve, &Given::Nothing)
}

/// # Errors
pub(super) fn requeue(record: &AnyTaskRecord) -> SessionResult<TaskState> {
  step(record, Event::Requeue, &Given::Nothing)
}

/// # Errors
pub(super) fn commit(
  record: &AnyTaskRecord,
  next: &TaskState,
  owned: OwnedWork,
) -> SessionResult<TaskState> {
  let committed = match next {
    TaskState::Running { .. } => Next::Running { checkpoint: GIVEN },
    TaskState::Waiting { policy: p, .. } => Next::Waiting {
      checkpoint: GIVEN,
      policy: policy(*p),
    },
    TaskState::Terminal { outcome: o } => Next::Ended {
      outcome: outcome(o, GIVEN),
    },
    TaskState::Pending { .. } | TaskState::Completing { .. } => {
      return Err(SessionError::error(format!(
        "Task {} cannot commit a {} state",
        record.id,
        status_name(next.status())
      )));
    }
  };
  step(
    record,
    Event::Commit {
      next: committed,
      owned_live: owned.is_live(),
    },
    &Given::Next(next),
  )
}

/// # Errors
pub(super) fn settle(
  record: &AnyTaskRecord,
  decided: &TaskOutcome,
  owned: OwnedWork,
) -> SessionResult<TaskState> {
  step(
    record,
    Event::Settle {
      outcome: outcome(decided, GIVEN),
      owned_live: owned.is_live(),
    },
    &Given::Outcome(decided),
  )
}

/// # Errors
pub(super) fn finalize(record: &AnyTaskRecord, owned: OwnedWork) -> SessionResult<TaskState> {
  step(
    record,
    Event::Finalize {
      owned_live: owned.is_live(),
    },
    &Given::Nothing,
  )
}

/// # Errors
pub(super) fn resume(record: &AnyTaskRecord) -> SessionResult<Resumed> {
  let resumed = expect_core(Entry::TaskLife, life::resume(model(&record.state, CURRENT)));
  Ok(Resumed {
    state: realize(resumed.state, &record.state, &Given::Nothing)?,
    check_fail_fast: resumed.check_fail_fast,
  })
}

pub(super) fn join(policy_of: JoinPolicy, members: &[Member]) -> life::Join {
  expect_core(Entry::TaskLife, life::join(policy(policy_of), members))
}

pub(super) fn mark_of(record: &AnyTaskRecord) -> Mark {
  if !record.abort_requested {
    Mark::Clear
  } else if record.abort_reason == Some(TaskAbortReason::Restart) {
    Mark::Restart
  } else {
    Mark::Request
  }
}

pub(super) fn with_mark(record: &AnyTaskRecord, mark: Mark) -> AnyTaskRecord {
  const FIELDS: [(bool, Option<TaskAbortReason>); 3] = [
    (false, None),
    (true, Some(TaskAbortReason::Restart)),
    (true, None),
  ];
  let (abort_requested, abort_reason) = FIELDS[mark as usize];
  AnyTaskRecord {
    abort_requested,
    abort_reason,
    ..record.clone()
  }
}

pub(super) fn merge(mark: Mark, by: Mark) -> Mark {
  expect_core(Entry::TaskLife, life::merge(mark, by))
}

pub(super) fn marked(record: &AnyTaskRecord, by: Mark) -> Option<AnyTaskRecord> {
  let mark = mark_of(record);
  let next = merge(mark, by);
  (next != mark).then(|| with_mark(record, next))
}

pub(super) fn cascade(owner: &AnyTaskRecord, rows: &[Row]) -> Vec<Mark> {
  expect_core(
    Entry::TaskLife,
    life::cascade(model(&owner.state, CURRENT), mark_of(owner), rows),
  )
}

#[cfg(test)]
#[path = "life_tests.rs"]
mod tests;
