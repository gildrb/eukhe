use crate::wire::Writer;
use crate::Entry;

/// Who stopped a job; a job that ended by itself has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopper {
  /// The agent's own code (`handle.kill()`).
  Agent,
  /// The user, from the bash view.
  User,
  /// An interrupt (a cancelled one-shot `await bash(...)`).
  Interrupt,
}

/// What becomes of a settled job's end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
  /// No news to the agent: no input, no row, no wake.
  Drop,
  /// Delivered as session input: steered into a busy turn, queued, an
  /// idle session resumed.
  Wake,
}

/// The notice of a job's end: `stopped_by` who stopped it (none when it
/// ended by itself), `taken` whether the agent's own call already holds its
/// result.
#[must_use]
pub fn notice(stopped_by: Option<Stopper>, taken: bool) -> Notice {
  let tag = match stopped_by {
    None => 0,
    Some(Stopper::Agent) => 1,
    Some(Stopper::User) => 2,
    Some(Stopper::Interrupt) => 3,
  };
  Entry::JobNotice.evaluate(Writer::new().tag(tag).bool(taken), |reader| {
    reader.choice("a job notice", &[Notice::Drop, Notice::Wake])
  })
}

#[cfg(test)]
#[path = "job_notice_tests.rs"]
mod tests;
