use eukhe_types::path_policy::{OwnRule, PathClass, RealPath};

use super::path_policy::{read_class, Names};
use crate::wire::{WireError, Writer};
use crate::Entry;

/// What an access does to the path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
  /// Reads it (a file, a listing, a search).
  Read,
  /// Writes, creates, moves or deletes it.
  Write,
}

/// The class of an access.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
  /// No own rule names it (or it reads): the path policy's class.
  Judged(PathClass),
  /// A write the own rule at this index names (the first that does):
  /// refused.
  Own(usize),
}

/// The class of `access` to `resolved` under the own rules `own`, the path
/// policy having judged it `judged` (`Po.class`): a write the first own
/// rule naming the real path names is [`Class::Own`] with that rule's
/// index; a read, or a write no rule names, is `judged`.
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
      // `tag_of` answers a tag below 2: this is 1.
      _ => Class::Own(
        usize::try_from(reader.nat()?).map_err(|_| WireError::malformed("an own rule's index"))?,
      ),
    })
  })
}

#[cfg(test)]
#[path = "path_own_tests.rs"]
mod tests;
