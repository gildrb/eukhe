use eukhe_bend::wire::Writer;
use eukhe_bend::{decide, Entry};

use crate::answer::{read_answer, write_answer, Answer};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Work {
  Running,
  Settled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum End {
  No,
  Run { work: Work, left: Option<String> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Step {
  pub(crate) held: Option<Answer>,
  pub(crate) send: Option<Answer>,
}

pub(crate) fn step(held: Option<&Answer>, answer: Option<&Answer>, end: &End) -> Step {
  decide(
    Entry::GatewayReport,
    |writer| {
      write_answer(writer, held);
      write_answer(writer, answer);
      match end {
        End::No => {
          writer.tag(0);
        }
        End::Run { work, left } => {
          writer.tag(1).bool(*work == Work::Running);
          writer.optional(left.as_deref(), Writer::str);
        }
      }
    },
    |reader| {
      Ok(Step {
        held: read_answer(reader)?,
        send: read_answer(reader)?,
      })
    },
  )
}

#[cfg(test)]
mod tests;
