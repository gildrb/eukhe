use crate::rules::verify::Label;
use crate::rules::work_left::Reading;
use crate::wire::Writer;
use crate::{Entry, Error};

/// Whether the run is autonomous.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
  /// The principal set the run to go on without a human.
  Autonomous,
  /// A run that ends at its final answer.
  Attended,
}

/// How the final answer ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
  /// A stop, a length cut, a tool use.
  Settled,
  /// An error or an abort.
  Broken,
}

/// The run's checks at this answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checks {
  /// The run has no check.
  Unchecked,
  /// The claim went back to the worker with its evidence.
  Returned,
  /// The claim ended with this label.
  Ended(Label),
}

/// Whether the run's budget admits work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Budget {
  /// It admits work (no budget, or one in its working phase).
  Working,
  /// It admits no more work (wrap-up, exhausted).
  Short,
}

/// The facts of one final answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
  pub mode: Mode,
  pub answer: Answer,
  pub checks: Checks,
  pub budget: Budget,
  /// The final-answer judge's reading of the answer.
  pub reading: Reading,
}

/// Why an autonomous run stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
  /// The checks ended the claim with this label.
  Checks(Label),
  /// The budget admits no more work.
  Budget,
}

/// What the run does at the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
  /// Nothing: the run is not autonomous, or the answer broke.
  Off,
  /// The checks' return continues the run; it adds nothing.
  Hold,
  /// Continue the run with its continuation prompt.
  Continue,
  /// Stop the run.
  Stop(Cause),
  /// The claim passed and the budget admits work: ask the final-answer
  /// judge for its reading, then decide again with it.
  Ask,
  /// The claim passed but the answer states work left: go on with the
  /// work the answer left.
  Finish,
}

fn write_facts(facts: Facts, request: &mut Writer) {
  request
    .bool(facts.mode == Mode::Autonomous)
    .tag(facts.answer as u32);
  match facts.checks {
    Checks::Unchecked => {
      request.tag(0);
    }
    Checks::Returned => {
      request.tag(1);
    }
    Checks::Ended(label) => {
      request.tag(2).tag(label.tag());
    }
  }
  request.tag(facts.budget as u32).tag(facts.reading.tag());
}

/// The step of an autonomous run at a final answer with `facts`.
///
/// # Errors
///
/// A compiled-core failure or a malformed reply (an inconsistent build).
pub fn step(facts: Facts) -> Result<Step, Error> {
  let mut request = Writer::new();
  write_facts(facts, &mut request);
  Entry::Autonomous.query(&mut request, |reader| {
    Ok(match reader.tag_of(6, "a step")? {
      0 => Step::Off,
      1 => Step::Hold,
      2 => Step::Continue,
      3 => Step::Stop(match reader.tag_of(2, "a stop cause")? {
        0 => Cause::Checks(Label::read(reader)?),
        // `tag_of` answers a tag below 2: this is 1.
        _ => Cause::Budget,
      }),
      4 => Step::Ask,
      // `tag_of` answers a tag below 6: this is 5.
      _ => Step::Finish,
    })
  })
}

#[cfg(test)]
#[path = "autonomous_tests.rs"]
mod tests;
