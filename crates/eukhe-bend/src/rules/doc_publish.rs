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
mod tests {
  use super::*;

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
