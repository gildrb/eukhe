//! The own paths (`bend/path_own.bend`, entry `bend/ffi_path_own.bend`;
//! `laws/path_own.bend`): the agent can't write eukhe's own config and
//! credentials, the session record or a protected file of a check under
//! acceptance (spec/README.md I3). The caller names those places as own
//! rules over real paths, resolves the path an access touches and asks its
//! class here, given the path policy's class of it: a write an own rule
//! names is [`Class::Own`] (refused); anything else keeps that class. Every
//! path component crosses as an id (equal names, equal ids).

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
                usize::try_from(reader.nat()?)
                    .map_err(|_| WireError::malformed("an own rule's index"))?,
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
        let write =
            |path: &str, judged| class(&own, &resolve(Path::new(path)), judged, Access::Write);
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
