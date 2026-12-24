use crate::wire::{Reader, WireError, Writer, NAT_MAX};
use crate::{Entry, Error};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettleFacts {
  pub busy: bool,
  pub jobs: u64,
  pub kernel_jobs: u64,
  pub children: u64,
  pub workflow_runs: u64,
  pub wakes: u64,
  pub unknown: bool,
  pub limit_hit: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settle {
  Done,
  Wait,
  GiveUp,
}

/// # Errors
pub fn settle(facts: &SettleFacts) -> Result<Settle, Error> {
  let mut request = Writer::new();
  request
    .bool(facts.busy)
    .nat(facts.jobs.min(NAT_MAX))
    .nat(facts.kernel_jobs.min(NAT_MAX))
    .nat(facts.children.min(NAT_MAX))
    .nat(facts.workflow_runs.min(NAT_MAX))
    .nat(facts.wakes.min(NAT_MAX))
    .bool(facts.unknown)
    .bool(facts.limit_hit);
  Entry::HeadlessSettle.query(&mut request, |reader| {
    reader.choice(
      "a settle decision",
      &[Settle::Done, Settle::Wait, Settle::GiveUp],
    )
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unanswered {
  ModelError,
  RunLimit,
  NoModel,
  ForcedTool,
  Faulted,
  Aborted,
  Reset,
  Stale,
  Withdrawn,
  Other,
  BudgetRefused,
}

impl Unanswered {
  #[must_use]
  pub fn from_reason(reason: &str) -> Self {
    match reason {
      "model_error" => Unanswered::ModelError,
      "run_limit" => Unanswered::RunLimit,
      "no_model" => Unanswered::NoModel,
      "forced_tool" => Unanswered::ForcedTool,
      "faulted" => Unanswered::Faulted,
      "aborted" => Unanswered::Aborted,
      "reset" => Unanswered::Reset,
      "stale" => Unanswered::Stale,
      "withdrawn" => Unanswered::Withdrawn,
      _ => Unanswered::Other,
    }
  }

  fn tag(self) -> u32 {
    self as u32
  }

  fn read(reader: &mut Reader<'_>) -> Result<Self, WireError> {
    reader.choice(
      "an unanswered reason",
      &[
        Self::ModelError,
        Self::RunLimit,
        Self::NoModel,
        Self::ForcedTool,
        Self::Faulted,
        Self::Aborted,
        Self::Reset,
        Self::Stale,
        Self::Withdrawn,
        Self::Other,
        Self::BudgetRefused,
      ],
    )
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunEnd {
  NoRun,
  Answered,
  Unanswered(Unanswered),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Primary {
  Nothing,
  Answer,
  Unfinished,
  ProviderError,
  Aborted,
  SlashOk,
  SlashFailed,
  BudgetRefused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
  Quiet,
  GaveUp,
  BudgetDeadline,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitFacts {
  pub command_failed: bool,
  pub wait: Wait,
  pub run: RunEnd,
  pub primary: Primary,
  pub compaction_failed: bool,
  pub budget_answered: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitCause {
  Answered,
  CommandFailed,
  GaveUp,
  RunFailed(Unanswered),
  ProviderError,
  Aborted,
  Unfinished,
  SlashFailed,
  CompactionFailed,
  BudgetLimited,
  BudgetUnanswered,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exit {
  pub code: u8,
  pub cause: ExitCause,
}

fn exit_code(reader: &mut Reader<'_>) -> Result<u8, WireError> {
  u8::try_from(reader.nat()?).map_err(|_| WireError::malformed("an exit code"))
}

/// # Errors
pub fn exit(facts: &ExitFacts) -> Result<Exit, Error> {
  let mut request = Writer::new();
  request.bool(facts.command_failed).tag(facts.wait as u32);
  match facts.run {
    RunEnd::NoRun => request.tag(0),
    RunEnd::Answered => request.tag(1),
    RunEnd::Unanswered(reason) => request.tag(2).tag(reason.tag()),
  };
  request
    .tag(facts.primary as u32)
    .bool(facts.compaction_failed)
    .bool(facts.budget_answered);
  Entry::HeadlessExit.query(&mut request, |reader| {
    let code = exit_code(reader)?;
    let cause = match reader.tag_of(11, "an exit cause")? {
      0 => ExitCause::Answered,
      1 => ExitCause::CommandFailed,
      2 => ExitCause::GaveUp,
      3 => ExitCause::RunFailed(Unanswered::read(reader)?),
      4 => ExitCause::ProviderError,
      5 => ExitCause::Aborted,
      6 => ExitCause::Unfinished,
      7 => ExitCause::SlashFailed,
      8 => ExitCause::CompactionFailed,
      9 => ExitCause::BudgetLimited,
      _ => ExitCause::BudgetUnanswered,
    };
    Ok(Exit { code, cause })
  })
}

impl ExitCause {
  fn write(self, request: &mut Writer) {
    match self {
      ExitCause::Answered => request.tag(0),
      ExitCause::CommandFailed => request.tag(1),
      ExitCause::GaveUp => request.tag(2),
      ExitCause::RunFailed(reason) => request.tag(3).tag(reason.tag()),
      ExitCause::ProviderError => request.tag(4),
      ExitCause::Aborted => request.tag(5),
      ExitCause::Unfinished => request.tag(6),
      ExitCause::SlashFailed => request.tag(7),
      ExitCause::CompactionFailed => request.tag(8),
      ExitCause::BudgetLimited => request.tag(9),
      ExitCause::BudgetUnanswered => request.tag(10),
    };
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Report {
  Unasked,
  Done,
  Left,
  Unjudged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
  Acted,
  ReadOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
  Stands,
  Incomplete,
  Unjudged,
  Ask,
}

pub const UNJUDGED_CODE: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskExit {
  pub code: u8,
  pub task: Task,
}

/// # Errors
pub fn task(cause: ExitCause, activity: Activity, report: Report) -> Result<TaskExit, Error> {
  let mut request = Writer::new();
  cause.write(&mut request);
  request
    .bool(match activity {
      Activity::Acted => true,
      Activity::ReadOnly => false,
    })
    .tag(report as u32);
  Entry::HeadlessTask.query(&mut request, |reader| {
    let code = exit_code(reader)?;
    let task = reader.choice(
      "a task",
      &[Task::Stands, Task::Incomplete, Task::Unjudged, Task::Ask],
    )?;
    Ok(TaskExit { code, task })
  })
}

#[cfg(test)]
mod tests {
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

  #[test]
  fn a_quiet_run_is_done() {
    assert_eq!(settle(&QUIET).unwrap(), Settle::Done);
    let at_limit = SettleFacts {
      limit_hit: true,
      ..QUIET
    };
    assert_eq!(settle(&at_limit).unwrap(), Settle::Done);
  }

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
}
