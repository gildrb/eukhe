use eukhe_bend::rules::task_life::{Join, Mark, Member, Row};
use eukhe_chord::json::JsonValue;
use serde_json::json;

use super::{
  cascade, commit, finalize, join, marked, requeue, reserve, resume, settle, with_mark, OwnedWork,
  Resumed,
};
use crate::types::{
  AnyTaskRecord, ConversationId, JoinPolicy, TaskId, TaskOutcome, TaskOutcomeError, TaskState,
};

fn phase(name: &str) -> JsonValue {
  JsonValue::from(json!({ "phase": name }))
}

fn record(state: TaskState) -> AnyTaskRecord {
  AnyTaskRecord {
    id: TaskId::from_number(7),
    conversation_id: ConversationId::from_number(1),
    kind: "k".to_owned(),
    version: 1,
    input: JsonValue::Null,
    owner: None,
    background: false,
    abort_requested: false,
    abort_reason: None,
    abandon_on_restart: false,
    state,
    memos: None,
    started_at: None,
    ended_at: None,
  }
}

fn done() -> TaskOutcome {
  TaskOutcome::Completed {
    result: JsonValue::from(json!(42)),
  }
}

fn faulted() -> TaskOutcome {
  TaskOutcome::Faulted {
    error: TaskOutcomeError {
      message: "boom".to_owned(),
      detail: None,
    },
  }
}

fn waiting(policy: JoinPolicy) -> TaskState {
  TaskState::Waiting {
    checkpoint: phase("wait"),
    on: vec![TaskId::from_number(8)],
    policy,
  }
}

fn running(name: &str) -> TaskState {
  TaskState::Running {
    checkpoint: phase(name),
  }
}

#[test]
fn a_reservation_runs_a_waiting_task_at_its_checkpoint_and_refuses_a_held_one() {
  assert_eq!(
    reserve(&record(waiting(JoinPolicy::AllSettled))).unwrap(),
    running("wait")
  );
  assert_eq!(
    reserve(&record(TaskState::Completing { outcome: done() }))
      .unwrap_err()
      .to_string(),
    "Task 7 is completing"
  );
}

#[test]
fn a_handover_puts_a_running_task_back_at_its_own_checkpoint() {
  assert_eq!(
    requeue(&record(running("a"))).unwrap(),
    TaskState::Pending {
      checkpoint: phase("a")
    }
  );
  assert_eq!(
    requeue(&record(waiting(JoinPolicy::FailFast)))
      .unwrap_err()
      .to_string(),
    "Task 7 is not running"
  );
}

#[test]
fn a_commit_holds_an_outcome_while_owned_work_lives_and_keeps_a_wait() {
  let current = record(running("a"));
  let ended = TaskState::Terminal { outcome: done() };
  assert_eq!(
    [
      commit(&current, &ended, OwnedWork::Live).unwrap(),
      commit(&current, &ended, OwnedWork::Gone).unwrap(),
      commit(&current, &waiting(JoinPolicy::FailFast), OwnedWork::Gone).unwrap(),
    ],
    [
      TaskState::Completing { outcome: done() },
      ended.clone(),
      waiting(JoinPolicy::FailFast),
    ]
  );
  assert_eq!(
    commit(
      &record(waiting(JoinPolicy::AllSettled)),
      &ended,
      OwnedWork::Gone
    )
    .unwrap_err()
    .to_string(),
    "Task 7 is not running"
  );
}

#[test]
fn a_scheduler_outcome_settles_a_live_task_and_never_a_terminal_one() {
  assert_eq!(
    [
      settle(
        &record(waiting(JoinPolicy::FailFast)),
        &faulted(),
        OwnedWork::Gone
      )
      .unwrap(),
      settle(&record(running("a")), &faulted(), OwnedWork::Live).unwrap(),
    ],
    [
      TaskState::Terminal { outcome: faulted() },
      TaskState::Completing { outcome: faulted() },
    ]
  );
  assert_eq!(
    settle(
      &record(TaskState::Terminal { outcome: done() }),
      &faulted(),
      OwnedWork::Gone
    )
    .unwrap_err()
    .to_string(),
    "Task 7 is terminal"
  );
}

#[test]
fn finalization_keeps_the_held_outcome() {
  let held = record(TaskState::Completing { outcome: faulted() });
  assert_eq!(
    [
      finalize(&held, OwnedWork::Live).unwrap(),
      finalize(&held, OwnedWork::Gone).unwrap(),
    ],
    [
      TaskState::Completing { outcome: faulted() },
      TaskState::Terminal { outcome: faulted() },
    ]
  );
}

#[test]
fn resume_requeues_a_running_task_and_checks_a_fail_fast_wait() {
  assert_eq!(
    [
      resume(&record(running("a"))).unwrap(),
      resume(&record(waiting(JoinPolicy::FailFast))).unwrap(),
      resume(&record(waiting(JoinPolicy::AllSettled))).unwrap(),
    ],
    [
      Resumed {
        state: TaskState::Pending {
          checkpoint: phase("a")
        },
        check_fail_fast: false,
      },
      Resumed {
        state: waiting(JoinPolicy::FailFast),
        check_fail_fast: true,
      },
      Resumed {
        state: waiting(JoinPolicy::AllSettled),
        check_fail_fast: false,
      },
    ]
  );
}

#[test]
fn a_fail_fast_join_aborts_the_live_tasks_that_did_not_fail() {
  let members = [
    Member {
      live: true,
      failed: false,
    },
    Member {
      live: false,
      failed: true,
    },
    Member {
      live: true,
      failed: true,
    },
  ];
  assert_eq!(
    [
      join(JoinPolicy::FailFast, &members),
      join(JoinPolicy::AllSettled, &members),
    ],
    [
      Join {
        ready: false,
        abort: vec![true, false, false],
      },
      Join {
        ready: false,
        abort: vec![false, false, false],
      },
    ]
  );
}

#[test]
fn a_request_replaces_a_restart_mark_and_never_the_reverse() {
  let restart = with_mark(&record(running("a")), Mark::Restart);
  let request = with_mark(&record(running("a")), Mark::Request);
  assert_eq!(
    [
      marked(&restart, Mark::Request),
      marked(&request, Mark::Restart),
      marked(&record(running("a")), Mark::Restart),
    ],
    [Some(request), None, Some(restart)]
  );
}

#[test]
fn a_cascade_marks_only_the_live_foreground_tasks_below_an_owner_with_intent() {
  let abandoned = with_mark(&record(running("a")), Mark::Restart);
  let row = |live, background, mark| Row {
    live,
    background,
    mark,
  };
  let rows = [
    row(true, false, Mark::Clear),
    row(true, true, Mark::Clear),
    row(false, false, Mark::Clear),
    row(true, false, Mark::Request),
  ];
  assert_eq!(
    [
      cascade(&abandoned, &rows),
      cascade(&record(running("a")), &rows),
    ],
    [
      vec![Mark::Restart, Mark::Clear, Mark::Clear, Mark::Request],
      vec![Mark::Clear, Mark::Clear, Mark::Clear, Mark::Request],
    ]
  );
}
