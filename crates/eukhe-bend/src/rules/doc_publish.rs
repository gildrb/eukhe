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
mod tests {
  use super::*;

  /// The table comes from the compiled core: only the base is replaced;
  /// other bytes are rebased onto three times, then refused.
  #[test]
  fn the_core_replaces_only_the_base() {
    let table: Vec<[Step; 3]> = (0..5)
      .map(|rebases| [Seen::Same, Seen::Gone, Seen::Moved].map(|seen| step(rebases, seen)))
      .collect();
    let (place, rebase, refuse) = (Step::Place, Step::Rebase, Step::Refuse);
    assert_eq!(
      table,
      vec![
        [place, refuse, rebase],
        [place, refuse, rebase],
        [place, refuse, rebase],
        [place, refuse, refuse],
        [place, refuse, refuse],
      ]
    );
  }
}
