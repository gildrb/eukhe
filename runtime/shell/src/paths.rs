use std::path::Path;

use eukhe_bend::rules::path_own::{self, Access, Class};
use eukhe_bend::rules::path_policy;
use eukhe_platform::path_policy::resolve;
use eukhe_types::path_policy::{OwnWrite, PathClass, PathPolicy, RealPath};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Judged {
  pub class: PathClass,
  pub holds_secret: bool,
}

#[must_use]
pub fn judge(policy: &PathPolicy, resolved: &RealPath) -> Judged {
  let (class, holds_secret) = path_policy::judge(policy, resolved);
  Judged {
    class,
    holds_secret,
  }
}

#[must_use]
pub fn judge_path(policy: &PathPolicy, absolute: &Path) -> Judged {
  judge(policy, &resolve(absolute))
}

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
