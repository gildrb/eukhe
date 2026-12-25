use crate::wire::{Reader, WireError, Writer, NAT_MAX};
use crate::{Entry, Error};

/// The facts of one settle check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettleFacts {
  /// The main conversation runs or holds queued input.
  pub busy: bool,
  /// Running session jobs (Cell, Shell).
  pub jobs: u64,
  /// Running kernel background commands.
  pub kernel_jobs: u64,
  /// Unsettled subagents.
  pub children: u64,
  /// Unsettled workflow runs.
  pub workflow_runs: u64,
  /// Settle notices being admitted right now.
  pub wakes: u64,
  /// The pending-work read failed.
  pub unknown: bool,
  /// The stated wait limit elapsed.
  pub limit_hit: bool,
}

/// What a headless run does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settle {
  /// Nothing is left: the run may stop.
  Done,
  /// Work is pending: keep waiting for it.
  Wait,
  /// Work is pending and the wait limit elapsed: stop waiting.
  GiveUp,
}

/// Whether a headless run may stop waiting. A count past the wire's
/// largest Nat is sent as that Nat: the rule reads only whether a count
/// is zero.
///
/// # Errors
///
/// A compiled-core failure or a malformed reply (an inconsistent build).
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

/// Why a run settled unanswered, in the closed vocabulary of the exit
/// rule.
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
  /// The budget refused the run's request: the run's failure is the
  /// budget refusal on its terminal entry (set by the runtime, never
  /// read from a reason).
  BudgetRefused,
}

impl Unanswered {
  /// The reason a run record names (`model_error`, `run_limit`,
  /// `no_model`, `forced_tool`, `faulted`, `aborted`, `reset`, `stale`,
  /// `withdrawn`); any other text is [`Unanswered::Other`].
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

/// How the last run settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunEnd {
  NoRun,
  Answered,
  Unanswered(Unanswered),
}

/// The terminal transcript entry of a headless run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Primary {
  /// No entry.
  Nothing,
  /// An assistant reply that stopped (stop, length).
  Answer,
  /// An assistant reply left unfinished (tool use, pending, deferred).
  Unfinished,
  /// An assistant reply that stopped with a provider error.
  ProviderError,
  /// An aborted assistant reply.
  Aborted,
  /// A slash command that succeeded.
  SlashOk,
  /// A slash command that failed.
  SlashFailed,
  /// A request the budget refused or stopped (its error carries the
  /// budget-refusal diagnostic).
  BudgetRefused,
}

/// How the settle wait ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
  /// Nothing ran that could wake the session.
  Quiet,
  /// The wait gave up at its limit.
  GaveUp,
  /// The wait ended at the time budget's deadline.
  BudgetDeadline,
}

/// The facts of a finished headless run.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitFacts {
  /// A session command prompt failed.
  pub command_failed: bool,
  /// How the settle wait ended.
  pub wait: Wait,
  /// The last run's settlement.
  pub run: RunEnd,
  /// The terminal transcript entry.
  pub primary: Primary,
  /// A compaction failed.
  pub compaction_failed: bool,
  /// The agent's budget phase is wrap-up or exhausted and its last
  /// reply is its final answer from the reserve, delivered.
  pub budget_answered: bool,
}

/// Why a headless run exits as it does.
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
  /// The budget ended the run after its final answer from the reserve.
  BudgetLimited,
  /// The budget ended the run before a final answer was delivered.
  BudgetUnanswered,
}

/// The exit of a headless run: the process code and its cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exit {
  pub code: u8,
  pub cause: ExitCause,
}

fn exit_code(reader: &mut Reader<'_>) -> Result<u8, WireError> {
  u8::try_from(reader.nat()?).map_err(|_| WireError::malformed("an exit code"))
}

/// The exit code of a finished headless run, and its cause.
///
/// # Errors
///
/// A compiled-core failure or a malformed reply (an inconsistent build).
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
      // `tag_of` answers a tag below 11: this is 10.
      _ => ExitCause::BudgetUnanswered,
    };
    Ok(Exit { code, cause })
  })
}

impl ExitCause {
  /// The cause as the exit entry spells it (`bend/ffi_headless_exit.bend`).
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

/// The judge's reading of a headless run's final answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Report {
  /// Not asked: the run did not answer, did not act, answered with no
  /// text, or the core has not asked yet.
  Unasked,
  /// The answer states no work of the task left.
  Done,
  /// The answer states work of the task left.
  Left,
  /// The judge gave no verdict (its request failed or was stopped, its
  /// reply was unreadable).
  Unjudged,
}

/// Whether a headless run acted: a tool call with an effect (an edit, a
/// write, a program run, a spawned child).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
  /// The run acted: its final answer is the judge's to read.
  Acted,
  /// The run only read and answered: it is never judged.
  ReadOnly,
}

/// What the exit of a headless run says of its task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
  /// The exit stands as [`exit`] decided it.
  Stands,
  /// The run answered with work left: its final answer states work
  /// left.
  Incomplete,
  /// The judge reads the run's final answer and gave no verdict on it:
  /// the run exits [`UNJUDGED_CODE`].
  Unjudged,
  /// The judge must read the run's final answer: ask it, then decide
  /// again with its reading.
  Ask,
}

/// The exit code of a headless run whose final answer the judge could not
/// read (`bend/headless_task.bend` `unjudged_code`): 0 is done, 1 a
/// failure or work left, 2 a usage error.
pub const UNJUDGED_CODE: u8 = 3;

/// The exit of a headless run's task: the process code and the task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskExit {
  pub code: u8,
  pub task: Task,
}

/// Whether the exit of a headless run whose exit had cause `cause`, that
/// acted or not (`activity`) and whose final answer the judge read as
/// `report` stands for its task, and the process code: an answered run
/// that acted whose answer states work left is incomplete (exit 1); one
/// whose answer the judge gave no verdict on is unjudged
/// ([`UNJUDGED_CODE`]); one that acted and has no reading yet asks for the
/// judge ([`Task::Ask`]); a run that did not act is never judged.
///
/// # Errors
///
/// A compiled-core failure or a malformed reply (an inconsistent build).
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
