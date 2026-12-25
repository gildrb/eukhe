use eukhe_bend::rules::task_life::{
  self as life, Event, Mark, Member, Next, Outcome, Refusal, Row,
};
use eukhe_bend::{expect_core, Entry};
use eukhe_chord::json::JsonValue;

use super::runtime::status_name;
use crate::session::{SessionError, SessionResult};
use crate::types::{AnyTaskRecord, JoinPolicy, TaskAbortReason, TaskOutcome, TaskState};

/// The handle of the record's own checkpoint or outcome.
const CURRENT: u64 = 0;
/// The handle of the checkpoint or outcome a transition brings.
const GIVEN: u64 = 1;

/// Whether ordinary owned work below a task is live, so a decided outcome
/// holds as `completing`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OwnedWork {
  Live,
  Gone,
}

/// A stored state after a restart.
#[derive(Debug, PartialEq)]
pub(super) struct Resumed {
  /// The state the new Harness schedules.
  pub(super) state: TaskState,
  /// A failFast wait: check its awaited tasks again.
  pub(super) check_fail_fast: bool,
}

/// What a transition brings besides the record: nothing, the state a
/// running task commits, or an outcome the scheduler decided.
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

/// A state as the core reads it, its payload named by `handle`.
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

/// Only a state can supply a checkpoint or a wait. A scheduler-decided
/// outcome is a payload in its own right, handled by `held`.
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

/// The record state the core's answer names, its payloads picked by handle.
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

/// The state a reservation writes: a pending, running or waiting task runs
/// at its checkpoint.
///
/// # Errors
///
/// A held or terminal task.
pub(super) fn reserve(record: &AnyTaskRecord) -> SessionResult<TaskState> {
  step(record, Event::Reserve, &Given::Nothing)
}

/// A running task handed back to pending at its checkpoint, for a
/// replacement definition.
///
/// # Errors
///
/// A task that is not running.
pub(super) fn requeue(record: &AnyTaskRecord) -> SessionResult<TaskState> {
  step(record, Event::Requeue, &Given::Nothing)
}

/// The state a running task's commit of `next` writes: a decided outcome
/// holds as `completing` while owned work is live.
///
/// # Errors
///
/// A task that is not running, or a `next` a runtime never commits
/// (pending, completing).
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

/// The state an outcome the scheduler decided writes for a live task that
/// is not held: `completing` while owned work is live, else terminal.
///
/// # Errors
///
/// A held or terminal task.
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

/// A held outcome once its owned work is checked: still `completing` while
/// it is live, else terminal with the same outcome.
///
/// # Errors
///
/// A task that holds no outcome.
pub(super) fn finalize(record: &AnyTaskRecord, owned: OwnedWork) -> SessionResult<TaskState> {
  step(
    record,
    Event::Finalize {
      owned_live: owned.is_live(),
    },
    &Given::Nothing,
  )
}

/// A stored state when a new Harness opens: a running task is pending at
/// its checkpoint, a failFast wait is checked again, nothing else changes.
///
/// # Errors
///
/// Only an answer that names a payload it was not given (an inconsistent
/// build).
pub(super) fn resume(record: &AnyTaskRecord) -> SessionResult<Resumed> {
  let resumed = expect_core(Entry::TaskLife, life::resume(model(&record.state, CURRENT)));
  Ok(Resumed {
    state: realize(resumed.state, &record.state, &Given::Nothing)?,
    check_fail_fast: resumed.check_fail_fast,
  })
}

/// The join of a `policy` wait over its awaited tasks, in order.
pub(super) fn join(policy_of: JoinPolicy, members: &[Member]) -> life::Join {
  expect_core(Entry::TaskLife, life::join(policy(policy_of), members))
}

/// The abort mark of a record.
pub(super) fn mark_of(record: &AnyTaskRecord) -> Mark {
  if !record.abort_requested {
    Mark::Clear
  } else if record.abort_reason == Some(TaskAbortReason::Restart) {
    Mark::Restart
  } else {
    Mark::Request
  }
}

/// The record with `mark`: `Restart` for an abandonment, `Request` for an
/// abort request, which replaces `Restart`.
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

/// The stronger of `mark` and `by`.
pub(super) fn merge(mark: Mark, by: Mark) -> Mark {
  expect_core(Entry::TaskLife, life::merge(mark, by))
}

/// The record marked with `by` merged into its mark, or `None` when its mark
/// already holds.
pub(super) fn marked(record: &AnyTaskRecord, by: Mark) -> Option<AnyTaskRecord> {
  let mark = mark_of(record);
  let next = merge(mark, by);
  (next != mark).then(|| with_mark(record, next))
}

/// The mark of each task an owner's walk reached, in order (`rows`): a
/// live foreground task below an owner with cancellation intent takes the
/// owner's reason; every other task keeps its mark.
pub(super) fn cascade(owner: &AnyTaskRecord, rows: &[Row]) -> Vec<Mark> {
  expect_core(
    Entry::TaskLife,
    life::cascade(model(&owner.state, CURRENT), mark_of(owner), rows),
  )
}

#[cfg(test)]
#[path = "life_tests.rs"]
mod tests;
