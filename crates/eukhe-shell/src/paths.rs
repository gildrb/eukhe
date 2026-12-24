use std::path::Path;

use eukhe_bend::rules::path_own::{self, Access, Class};
use eukhe_bend::rules::path_policy;
use eukhe_types::path_policy::{resolve, OwnWrite, PathClass, PathPolicy, RealPath};

/// The judgment of one resolved path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Judged {
  pub class: PathClass,
  /// It is a secret or a directory that holds one: a recursive read of
  /// it reads a secret.
  pub holds_secret: bool,
}

/// The judgment of `resolved` under `policy`, on its real path as it is
/// (`judge` in `bend/path_policy.bend`, through `bend/ffi_path_policy.bend`).
#[must_use]
pub fn judge(policy: &PathPolicy, resolved: &RealPath) -> Judged {
  let (class, holds_secret) = path_policy::judge(policy, resolved);
  Judged {
    class,
    holds_secret,
  }
}

/// The judgment of `absolute`, on its real path ([`resolve`]).
#[must_use]
pub fn judge_path(policy: &PathPolicy, absolute: &Path) -> Judged {
  judge(policy, &resolve(absolute))
}

/// The own path a write to `resolved` (judged `judged`) reaches, with why
/// it is own; `None` when no own rule covers it (a Tree rule's path or
/// anything under it, a Dir rule's directory or an entry directly in it).
/// The first rule that covers it names it (`class` in
/// `bend/path_own.bend`, through `bend/ffi_path_own.bend`).
#[must_use]
pub fn own_write(policy: &PathPolicy, resolved: &RealPath, judged: PathClass) -> Option<OwnWrite> {
  let own = policy.own();
  match path_own::class(own, resolved, judged, Access::Write) {
    Class::Own(index) => Some(OwnWrite {
      path: resolved.path().to_path_buf(),
      kind: own.get(index)?.kind,
    }),
    Class::Judged(_) => None,
  }
}

#[cfg(test)]
mod tests;
