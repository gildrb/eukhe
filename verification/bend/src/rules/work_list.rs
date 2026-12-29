use crate::wire::{Reader, WireError, Writer};
use crate::Entry;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
  Finished,
  Stopped { left: Vec<usize> },
}

#[must_use]
pub fn outcome(done: &[bool]) -> Outcome {
  let mut request = Writer::new();
  request.list(done, |w, item| {
    w.bool(*item);
  });
  Entry::WorkList.evaluate(&mut request, |reader| {
    if reader.tag_of(2, "a work list hand-back")? == 0 {
      return Ok(Outcome::Finished);
    }
    let left = reader.list(|reader| position(reader, done.len()))?;
    Ok(Outcome::Stopped { left })
  })
}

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
