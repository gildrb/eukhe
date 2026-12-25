use crate::wire::Writer;
use crate::Entry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
  Same,
  Gone,
  Moved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
  Place,
  Rebase,
  Refuse,
}

#[must_use]
pub fn step(rebases: u32, seen: Seen) -> Step {
  let tag = seen as u32;
  Entry::DocPublish.evaluate(Writer::new().u32(rebases).tag(tag), |reader| {
    reader.choice("a publish step", &[Step::Place, Step::Rebase, Step::Refuse])
  })
}

#[cfg(test)]
#[path = "doc_publish_tests.rs"]
mod tests;
