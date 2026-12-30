use crate::wire::Writer;
use crate::Entry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopper {
  Agent,
  User,
  Interrupt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
  Drop,
  Wake,
}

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
