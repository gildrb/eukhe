use crate::rules::verify::Label;
use crate::rules::work_left::Reading;
use crate::wire::Writer;
use crate::{Entry, Error};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
  Autonomous,
  Attended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
  Settled,
  Broken,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checks {
  Unchecked,
  Returned,
  Ended(Label),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Budget {
  Working,
  Short,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
  pub mode: Mode,
  pub answer: Answer,
  pub checks: Checks,
  pub budget: Budget,
  pub reading: Reading,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
  Checks(Label),
  Budget,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
  Off,
  Hold,
  Continue,
  Stop(Cause),
  Ask,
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

/// # Errors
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
        _ => Cause::Budget,
      }),
      4 => Step::Ask,
      _ => Step::Finish,
    })
  })
}

#[cfg(test)]
#[path = "autonomous_tests.rs"]
mod tests;
