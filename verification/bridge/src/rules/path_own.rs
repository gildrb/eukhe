use eukhe_types::path_policy::{OwnRule, PathClass, RealPath};

use super::path_policy::{read_class, Names};
use crate::wire::{WireError, Writer};
use crate::Entry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
  Read,
  Write,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
  Judged(PathClass),
  Own(usize),
}

#[must_use]
pub fn class(own: &[OwnRule], resolved: &RealPath, judged: PathClass, access: Access) -> Class {
  let mut names = Names::default();
  let mut request = Writer::new();
  names.own(&mut request, own);
  names.resolved(&mut request, resolved.path());
  request.nat(judged as u64).bool(access == Access::Write);
  Entry::PathOwn.evaluate(&mut request, |reader| {
    Ok(match reader.tag_of(2, "a write class")? {
      0 => Class::Judged(read_class(reader)?),
      _ => Class::Own(
        usize::try_from(reader.nat()?).map_err(|_| WireError::malformed("an own rule's index"))?,
      ),
    })
  })
}

#[cfg(test)]
#[path = "path_own_tests.rs"]
mod tests;
