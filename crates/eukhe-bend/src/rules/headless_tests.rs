use super::*;

const QUIET: SettleFacts = SettleFacts {
  busy: false,
  jobs: 0,
  kernel_jobs: 0,
  children: 0,
  workflow_runs: 0,
  wakes: 0,
  unknown: false,
  limit_hit: false,
};

/// Nothing left: done, at the limit or not.
#[test]
fn a_quiet_run_is_done() {
  assert_eq!(settle(&QUIET).unwrap(), Settle::Done);
  let at_limit = SettleFacts {
    limit_hit: true,
    ..QUIET
  };
  assert_eq!(settle(&at_limit).unwrap(), Settle::Done);
}

/// Each kind of pending work keeps the run waiting below the limit
/// and gives up at it.
#[test]
fn pending_work_waits_then_gives_up() {
  let pending = [
    SettleFacts {
      busy: true,
      ..QUIET
    },
    SettleFacts { jobs: 1, ..QUIET },
    SettleFacts {
      kernel_jobs: 2,
      ..QUIET
    },
    SettleFacts {
      children: 3,
      ..QUIET
    },
    SettleFacts {
      workflow_runs: 1,
      ..QUIET
    },
    SettleFacts { wakes: 1, ..QUIET },
    SettleFacts {
      unknown: true,
      ..QUIET
    },
    SettleFacts {
      jobs: u64::MAX,
      ..QUIET
    },
  ];
  for facts in pending {
    assert_eq!(settle(&facts).unwrap(), Settle::Wait, "{facts:?}");
    let at_limit = SettleFacts {
      limit_hit: true,
      ..facts
    };
    assert_eq!(settle(&at_limit).unwrap(), Settle::GiveUp, "{facts:?}");
  }
}

const ANSWERED: ExitFacts = ExitFacts {
  command_failed: false,
  wait: Wait::Quiet,
  run: RunEnd::Answered,
  primary: Primary::Answer,
  compaction_failed: false,
  budget_answered: false,
};

fn failed(cause: ExitCause) -> Exit {
  Exit { code: 1, cause }
}

#[test]
fn an_answered_run_exits_zero() {
  assert_eq!(
    exit(&ANSWERED).unwrap(),
    Exit {
      code: 0,
      cause: ExitCause::Answered
    }
  );
  let slash = ExitFacts {
    run: RunEnd::NoRun,
    primary: Primary::SlashOk,
    ..ANSWERED
  };
  assert_eq!(exit(&slash).unwrap().code, 0);
}

#[test]
fn a_failed_command_exits_one_before_everything() {
  let facts = ExitFacts {
    command_failed: true,
    wait: Wait::GaveUp,
    run: RunEnd::Unanswered(Unanswered::ModelError),
    primary: Primary::ProviderError,
    compaction_failed: true,
    budget_answered: true,
  };
  assert_eq!(exit(&facts).unwrap(), failed(ExitCause::CommandFailed));
}

#[test]
fn a_give_up_exits_one_before_the_run() {
  let facts = ExitFacts {
    wait: Wait::GaveUp,
    run: RunEnd::Unanswered(Unanswered::Faulted),
    budget_answered: true,
    ..ANSWERED
  };
  assert_eq!(exit(&facts).unwrap(), failed(ExitCause::GaveUp));
}

#[test]
fn every_run_failure_exits_one_before_the_transcript() {
  for reason in [
    Unanswered::ModelError,
    Unanswered::RunLimit,
    Unanswered::NoModel,
    Unanswered::ForcedTool,
    Unanswered::Faulted,
    Unanswered::Aborted,
    Unanswered::Other,
  ] {
    let facts = ExitFacts {
      run: RunEnd::Unanswered(reason),
      primary: Primary::Unfinished,
      ..ANSWERED
    };
    assert_eq!(exit(&facts).unwrap(), failed(ExitCause::RunFailed(reason)));
  }
}

/// A reset, a stale run and a withdrawn input are no failure of the
/// run: the transcript decides.
#[test]
fn a_reset_stale_or_withdrawn_run_falls_through() {
  for reason in [Unanswered::Reset, Unanswered::Stale, Unanswered::Withdrawn] {
    let clean = ExitFacts {
      run: RunEnd::Unanswered(reason),
      ..ANSWERED
    };
    assert_eq!(exit(&clean).unwrap().code, 0);
    let aborted = ExitFacts {
      primary: Primary::Aborted,
      ..clean
    };
    assert_eq!(exit(&aborted).unwrap(), failed(ExitCause::Aborted));
  }
}

#[test]
fn a_failed_transcript_entry_exits_one_before_the_flags() {
  for (primary, cause) in [
    (Primary::ProviderError, ExitCause::ProviderError),
    (Primary::Aborted, ExitCause::Aborted),
    (Primary::Unfinished, ExitCause::Unfinished),
    (Primary::SlashFailed, ExitCause::SlashFailed),
  ] {
    let facts = ExitFacts {
      primary,
      compaction_failed: true,
      ..ANSWERED
    };
    assert_eq!(exit(&facts).unwrap(), failed(cause));
  }
}

#[test]
fn a_failed_compaction_exits_one() {
  let facts = ExitFacts {
    primary: Primary::Nothing,
    compaction_failed: true,
    ..ANSWERED
  };
  assert_eq!(exit(&facts).unwrap(), failed(ExitCause::CompactionFailed));
}

/// The budget ended the run after its final answer from the reserve:
/// the wait at the deadline, a run and a terminal entry the budget
/// refused are no failure, and the run is budget-limited. Without that
/// answer each of them exits 1 as budget-unanswered.
#[test]
fn a_used_up_budget_exits_by_its_final_answer() {
  let deadline = ExitFacts {
    wait: Wait::BudgetDeadline,
    ..ANSWERED
  };
  let refused = ExitFacts {
    run: RunEnd::Unanswered(Unanswered::BudgetRefused),
    primary: Primary::BudgetRefused,
    ..ANSWERED
  };
  let answered = |facts: ExitFacts| ExitFacts {
    budget_answered: true,
    ..facts
  };
  let limited = Exit {
    code: 0,
    cause: ExitCause::BudgetLimited,
  };
  assert_eq!(
    [
      exit(&answered(deadline)).unwrap(),
      exit(&answered(refused)).unwrap(),
      exit(&answered(ANSWERED)).unwrap(),
      exit(&deadline).unwrap(),
      exit(&refused).unwrap(),
    ],
    [
      limited,
      limited,
      limited,
      failed(ExitCause::BudgetUnanswered),
      failed(ExitCause::BudgetUnanswered),
    ]
  );
}

/// The final answer from the reserve hides no other failure.
#[test]
fn a_final_answer_from_the_reserve_keeps_other_failures() {
  let at_deadline = ExitFacts {
    wait: Wait::BudgetDeadline,
    budget_answered: true,
    ..ANSWERED
  };
  assert_eq!(
    [
      exit(&ExitFacts {
        run: RunEnd::Unanswered(Unanswered::ModelError),
        ..at_deadline
      })
      .unwrap(),
      exit(&ExitFacts {
        primary: Primary::ProviderError,
        ..at_deadline
      })
      .unwrap(),
      exit(&ExitFacts {
        compaction_failed: true,
        ..at_deadline
      })
      .unwrap(),
    ],
    [
      failed(ExitCause::RunFailed(Unanswered::ModelError)),
      failed(ExitCause::ProviderError),
      failed(ExitCause::CompactionFailed),
    ]
  );
}

/// An answered run that acted and whose final answer states work left
/// did not finish its task: it exits 1 as incomplete. An acted answer
/// not read yet asks for the judge; one the judge gave no verdict on
/// exits 3. A run that did not act is never judged; without work left,
/// or with any other cause, the exit stands.
#[test]
fn an_answer_with_work_left_is_incomplete() {
  let incomplete = TaskExit {
    code: 1,
    task: Task::Incomplete,
  };
  let stands = |code| TaskExit {
    code,
    task: Task::Stands,
  };
  let three = |task| TaskExit {
    code: UNJUDGED_CODE,
    task,
  };
  let answered = |activity, report| task(ExitCause::Answered, activity, report).unwrap();
  let acted = |report| answered(Activity::Acted, report);
  assert_eq!(
    [
      acted(Report::Left),
      acted(Report::Unjudged),
      acted(Report::Unasked),
      acted(Report::Done),
      answered(Activity::ReadOnly, Report::Unasked),
      answered(Activity::ReadOnly, Report::Left),
      task(ExitCause::BudgetLimited, Activity::Acted, Report::Left).unwrap(),
      task(
        ExitCause::RunFailed(Unanswered::Stale),
        Activity::Acted,
        Report::Left
      )
      .unwrap(),
      task(ExitCause::GaveUp, Activity::Acted, Report::Unasked).unwrap(),
    ],
    [
      incomplete,
      three(Task::Unjudged),
      three(Task::Ask),
      stands(0),
      stands(0),
      stands(0),
      stands(0),
      stands(1),
      stands(1),
    ]
  );
}

/// Every cause the exit rule answers reaches the task rule intact: the
/// code of a standing exit is the exit's own.
#[test]
fn every_cause_keeps_its_code_without_work_left() {
  let reasons = [
    Unanswered::ModelError,
    Unanswered::RunLimit,
    Unanswered::NoModel,
    Unanswered::ForcedTool,
    Unanswered::Faulted,
    Unanswered::Aborted,
    Unanswered::Reset,
    Unanswered::Stale,
    Unanswered::Withdrawn,
    Unanswered::Other,
    Unanswered::BudgetRefused,
  ];
  let causes = [
    (ExitCause::Answered, 0),
    (ExitCause::CommandFailed, 1),
    (ExitCause::GaveUp, 1),
    (ExitCause::ProviderError, 1),
    (ExitCause::Aborted, 1),
    (ExitCause::Unfinished, 1),
    (ExitCause::SlashFailed, 1),
    (ExitCause::CompactionFailed, 1),
    (ExitCause::BudgetLimited, 0),
    (ExitCause::BudgetUnanswered, 1),
  ]
  .into_iter()
  .chain(reasons.map(|reason| (ExitCause::RunFailed(reason), 1)));
  for (cause, code) in causes {
    assert_eq!(
      task(cause, Activity::Acted, Report::Done).unwrap(),
      TaskExit {
        code,
        task: Task::Stands
      },
      "{cause:?}"
    );
  }
}

#[test]
fn reasons_map_to_the_closed_vocabulary() {
  let read: Vec<Unanswered> = [
    "model_error",
    "run_limit",
    "no_model",
    "forced_tool",
    "faulted",
    "aborted",
    "reset",
    "stale",
    "withdrawn",
    "provider_down",
  ]
  .into_iter()
  .map(Unanswered::from_reason)
  .collect();
  assert_eq!(
    read,
    [
      Unanswered::ModelError,
      Unanswered::RunLimit,
      Unanswered::NoModel,
      Unanswered::ForcedTool,
      Unanswered::Faulted,
      Unanswered::Aborted,
      Unanswered::Reset,
      Unanswered::Stale,
      Unanswered::Withdrawn,
      Unanswered::Other,
    ]
  );
}
