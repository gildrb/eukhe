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
#[path = "headless_tests.rs"]
mod tests;
