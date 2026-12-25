use crate::wire::{Reader, WireError, Writer};
use crate::{expect_core, Entry, Stepper};

/// Which attempt of a call opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attempt {
  /// The call's first run.
  First,
  /// A rerun after a restart.
  Rerun,
}

/// What an open journals in the call's slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Begin {
  /// The slot goes running.
  Start,
  /// What the interrupted attempt published is cleared.
  Clear,
}

/// How a call settles, with what its execute returned.
#[derive(Debug)]
pub enum Ending<T, E> {
  /// With the tool's result.
  Finished(T),
  /// With the tool's error: it threw, its signal not aborted.
  Failed(E),
  /// Aborted: the abort handler settles it from the progress board.
  Cancelled(E),
}

/// One tool call, kept in the compiled core.
#[derive(Debug)]
pub struct CallJournal {
  stepper: Stepper,
}

impl CallJournal {
  /// The call of `attempt`, and what its open journals.
  #[must_use]
  pub fn open(attempt: Attempt) -> (Self, Begin) {
    let opened = Stepper::open_with(
      Entry::ToolCall,
      |w| {
        w.bool(attempt == Attempt::First);
      },
      get_begin,
    );
    let (stepper, begin) = expect_core(Entry::ToolCall, opened);
    (CallJournal { stepper }, begin)
  }

  /// The tool reports: whether the report is stored (false once the
  /// call ended).
  pub fn report(&mut self) -> bool {
    self.stepper.decide(
      |w| {
        w.tag(0);
      },
      get_report,
    )
  }

  /// The tool's execute returned `executed`, its signal `aborted` or
  /// not: how the call settles, or `None` when it had already ended
  /// (nothing to do).
  pub fn end<T, E>(&mut self, executed: Result<T, E>, aborted: bool) -> Option<Ending<T, E>> {
    let how = self.stepper.decide(
      |w| {
        w.tag(1).bool(executed.is_err()).bool(aborted);
      },
      get_end,
    )?;
    Some(expect_core(Entry::ToolCall, ending(how, executed)))
  }
}

/// How a settle reads: 0 finished, 1 failed, 2 cancelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
  Finished,
  Failed,
  Cancelled,
}

fn get_begin(r: &mut Reader<'_>) -> Result<Begin, WireError> {
  r.choice("an open's record", &[Begin::Start, Begin::Clear])
}

fn get_report(r: &mut Reader<'_>) -> Result<bool, WireError> {
  Ok(r.tag_of(2, "a report's answer: keep or refuse")? == 0)
}

fn get_end(r: &mut Reader<'_>) -> Result<Option<How>, WireError> {
  Ok(match r.tag_of(4, "an end's answer")? {
    2 => Some(r.choice(
      "a settle's ending",
      &[How::Finished, How::Failed, How::Cancelled],
    )?),
    3 => None,
    // Tags 0 and 1 answer a report.
    _ => return Err(WireError::malformed("an end's answer: settle or late")),
  })
}

/// The settle `how` with what the execute returned: a finish carries its
/// result, a failure or a cancel its error.
fn ending<T, E>(how: How, executed: Result<T, E>) -> Result<Ending<T, E>, WireError> {
  match (how, executed) {
    (How::Finished, Ok(result)) => Ok(Ending::Finished(result)),
    (How::Failed, Err(error)) => Ok(Ending::Failed(error)),
    (How::Cancelled, Err(error)) => Ok(Ending::Cancelled(error)),
    (How::Finished, Err(_)) | (How::Failed | How::Cancelled, Ok(_)) => Err(WireError::malformed(
      "a settle as the execute ended: finished on a result, else failed or cancelled",
    )),
  }
}

/// A tool's replay policy: whether a run a restart interrupted may run
/// again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Replay {
  /// It may run again.
  Safe,
  /// It may have changed state: it never runs twice.
  Unsafe,
}

/// Why the abort handler runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbortCause {
  /// An abort was asked for.
  Requested,
  /// A restart abandoned the task.
  Restart,
}

/// Whether the call's intent was recorded before the abort.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intent {
  /// Not recorded: the call never started.
  Unrecorded,
  /// Recorded: the call may have run.
  Recorded,
}

/// What the call phase does.
#[derive(Debug, PartialEq, Eq)]
pub enum Enter<C, T> {
  /// Record the intent, then execute.
  Run { call: C, tool: T },
  /// Settle `tool_unavailable`: the tool is no longer offered; nothing ran.
  Unavailable(C),
  /// No committed entry holds the call: nothing runs, nothing settles.
  Missing,
}

/// What the execute phase does after a restart.
#[derive(Debug, PartialEq, Eq)]
pub enum Recover<C, T> {
  /// Execute again.
  Rerun { call: C, tool: T },
  /// Settle `interrupted`: the call may have partially run; it does not
  /// run again. The tool, when still offered, says how it keeps output.
  Interrupted { call: C, tool: Option<T> },
  /// No committed entry holds the call: nothing runs, nothing settles.
  Missing,
}

/// How the abort handler settles.
#[derive(Debug, PartialEq, Eq)]
pub enum Stop<C> {
  /// `aborted`.
  Aborted(C),
  /// `interrupted`: a restart after the intent; the call may have run.
  Interrupted(C),
  /// `abandoned`: a restart before the intent; the call never started.
  Abandoned(C),
  /// No committed entry holds the call: nothing settles.
  Missing,
}

/// The gate's answer: 0 run, 1 missing, 2 unavailable, 3 rerun,
/// 4 interrupted, 5 aborted, 6 abandoned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Go {
  Run,
  Missing,
  Unavailable,
  Rerun,
  Interrupted,
  Aborted,
  Abandoned,
}

/// The call phase of `call` (the call a committed entry holds, if any),
/// with `tool` (the tool offered now and its policy, if any).
#[must_use]
pub fn enter<C, T>(call: Option<C>, tool: Option<(T, Replay)>) -> Enter<C, T> {
  let mut request = Writer::new();
  request.tag(0).bool(call.is_some());
  put_now(&mut request, tool.as_ref().map(|(_, replay)| *replay));
  let go = ask(&mut request);
  expect_core(
    Entry::ToolCall,
    match (go, call, tool) {
      (Go::Run, Some(call), Some((tool, _))) => Ok(Enter::Run { call, tool }),
      (Go::Unavailable, Some(call), None) => Ok(Enter::Unavailable(call)),
      (Go::Missing, None, _) => Ok(Enter::Missing),
      (
        Go::Run
        | Go::Unavailable
        | Go::Missing
        | Go::Rerun
        | Go::Interrupted
        | Go::Aborted
        | Go::Abandoned,
        _,
        _,
      ) => Err(WireError::malformed(
        "an enter's answer: run a found call of an offered tool, \
                           unavailable without the tool, missing without the call",
      )),
    },
  )
}

/// The execute phase of `call` after a restart: its intent recorded
/// `stored`; `tool` is the tool offered now and its policy, if any.
#[must_use]
pub fn recover<C, T>(call: Option<C>, stored: Replay, tool: Option<(T, Replay)>) -> Recover<C, T> {
  let mut request = Writer::new();
  request.tag(1).bool(call.is_some());
  put_replay(&mut request, stored);
  put_now(&mut request, tool.as_ref().map(|(_, replay)| *replay));
  let go = ask(&mut request);
  let tool = tool.map(|(tool, _)| tool);
  expect_core(
    Entry::ToolCall,
    match (go, call, tool) {
      (Go::Rerun, Some(call), Some(tool)) => Ok(Recover::Rerun { call, tool }),
      (Go::Interrupted, Some(call), tool) => Ok(Recover::Interrupted { call, tool }),
      (Go::Missing, None, _) => Ok(Recover::Missing),
      (
        Go::Run
        | Go::Unavailable
        | Go::Missing
        | Go::Rerun
        | Go::Interrupted
        | Go::Aborted
        | Go::Abandoned,
        _,
        _,
      ) => Err(WireError::malformed(
        "a recovery's answer: rerun a found call of an offered tool, \
                           interrupted for a found call, missing without the call",
      )),
    },
  )
}

/// The abort handler of `call` (the call a committed entry holds, if any).
#[must_use]
pub fn stop<C>(call: Option<C>, cause: AbortCause, intent: Intent) -> Stop<C> {
  let mut request = Writer::new();
  request
    .tag(2)
    .bool(call.is_some())
    .bool(cause == AbortCause::Restart)
    .bool(intent == Intent::Recorded);
  let go = ask(&mut request);
  expect_core(
    Entry::ToolCall,
    match (go, call) {
      (Go::Aborted, Some(call)) => Ok(Stop::Aborted(call)),
      (Go::Interrupted, Some(call)) => Ok(Stop::Interrupted(call)),
      (Go::Abandoned, Some(call)) => Ok(Stop::Abandoned(call)),
      (Go::Missing, None) => Ok(Stop::Missing),
      (
        Go::Run
        | Go::Unavailable
        | Go::Missing
        | Go::Rerun
        | Go::Interrupted
        | Go::Aborted
        | Go::Abandoned,
        _,
      ) => Err(WireError::malformed(
        "an abort's answer: a settle for a found call, missing without it",
      )),
    },
  )
}

fn put_replay(request: &mut Writer, replay: Replay) -> &mut Writer {
  request.tag(replay as u32)
}

/// The tool as resolved now: 0 gone, 1 offered (its policy follows).
fn put_now(request: &mut Writer, tool: Option<Replay>) {
  request.optional(tool, put_replay);
}

/// The gate's answer to the question `request` spells.
fn ask(request: &mut Writer) -> Go {
  Entry::ToolCall.evaluate(request, |r| {
    r.choice(
      "a gate's answer",
      &[
        Go::Run,
        Go::Missing,
        Go::Unavailable,
        Go::Rerun,
        Go::Interrupted,
        Go::Aborted,
        Go::Abandoned,
      ],
    )
  })
}

#[cfg(test)]
#[path = "tool_call_tests.rs"]
mod tests;
