use crate::wire::Writer;
use crate::Entry;

/// What the re-check of the target met.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
  /// The target holds the bytes the edit was based on.
  Same,
  /// No file is there.
  Gone,
  /// Other bytes are there.
  Moved,
}

/// What the publish does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
  /// Rename the new bytes over the target.
  Place,
  /// Rebase the edit onto the target's bytes, write them, re-check.
  Rebase,
  /// Write nothing: the target keeps its bytes.
  Refuse,
}

/// The next step of a publish that rebased `rebases` times and then met
/// `seen`.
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
