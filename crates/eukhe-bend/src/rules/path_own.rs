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
mod tests {
  use std::path::Path;

  use eukhe_types::path_policy::{resolve, OwnKind, OwnPath, OwnRule, PathClass};

  use super::{class, Access, Class};

  #[test]
  fn a_write_an_own_rule_names_is_own_at_the_first_such_rule() {
    let own = [
      OwnRule {
        path: OwnPath::Tree("/h/.eukhe/agent/sessions".into()),
        kind: OwnKind::Config,
      },
      OwnRule {
        path: OwnPath::Tree("/h/w/settings.json".into()),
        kind: OwnKind::Config,
      },
      OwnRule {
        path: OwnPath::Dir("/h/.eukhe/agent".into()),
        kind: OwnKind::Config,
      },
    ];
    let write = |path: &str, judged| class(&own, &resolve(Path::new(path)), judged, Access::Write);
    assert_eq!(
      (
        write(
          "/h/.eukhe/agent/sessions/s1/log.jsonl",
          PathClass::Protected
        ),
        write("/h/.eukhe/agent/sessions", PathClass::Protected),
        write("/h/w/settings.json", PathClass::Inside),
        write("/h/.eukhe/agent/auth.json", PathClass::Secret),
        write("/h/.eukhe/agent", PathClass::Protected),
      ),
      (
        Class::Own(0),
        Class::Own(0),
        Class::Own(1),
        Class::Own(2),
        Class::Own(2)
      )
    );
  }

  #[test]
  fn a_read_or_a_write_no_rule_names_keeps_the_judged_class() {
    let own = [OwnRule {
      path: OwnPath::Dir("/h/.eukhe/agent".into()),
      kind: OwnKind::Config,
    }];
    assert_eq!(
      (
        class(
          &own,
          &resolve(Path::new("/h/.eukhe/agent/auth.json")),
          PathClass::Secret,
          Access::Read
        ),
        class(
          &own,
          &resolve(Path::new("/h/.eukhe/agent/cache/x")),
          PathClass::Protected,
          Access::Write
        ),
        class(
          &own,
          &resolve(Path::new("/h/.eukhe")),
          PathClass::Protected,
          Access::Write
        ),
        class(
          &own,
          &resolve(Path::new("/h/w/src/main.rs")),
          PathClass::Inside,
          Access::Write
        ),
      ),
      (
        Class::Judged(PathClass::Secret),
        Class::Judged(PathClass::Protected),
        Class::Judged(PathClass::Protected),
        Class::Judged(PathClass::Inside)
      )
    );
  }
}
