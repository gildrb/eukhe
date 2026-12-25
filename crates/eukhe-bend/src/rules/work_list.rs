use crate::wire::{Reader, WireError, Writer};
use crate::Entry;

/// The hand-back of a work list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
  /// Every item is done.
  Finished,
  /// The positions of the items not done, ascending.
  Stopped { left: Vec<usize> },
}

/// The hand-back of the items `done` marks, one per item in the parent's
/// order: `true` only for an item the child accounted done.
#[must_use]
pub fn outcome(done: &[bool]) -> Outcome {
  let mut request = Writer::new();
  request.list(done, |w, item| {
    w.bool(*item);
  });
  Entry::WorkList.evaluate(&mut request, |reader| {
    // tag_of refuses a tag past 1: 0 finished, 1 stopped.
    if reader.tag_of(2, "a work list hand-back")? == 0 {
      return Ok(Outcome::Finished);
    }
    let left = reader.list(|reader| position(reader, done.len()))?;
    Ok(Outcome::Stopped { left })
  })
}

/// One position of an item left, below `items`.
fn position(reader: &mut Reader<'_>, items: usize) -> Result<usize, WireError> {
  let at = reader.nat()?;
  usize::try_from(at)
    .ok()
    .filter(|at| *at < items)
    .ok_or(WireError::malformed("the position of an item"))
}

#[cfg(test)]
#[path = "work_list_tests.rs"]
mod tests;
