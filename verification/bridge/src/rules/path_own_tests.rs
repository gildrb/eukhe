use std::path::Path;

use eukhe_platform::path_policy::resolve;
use eukhe_types::path_policy::{OwnKind, OwnPath, OwnRule, PathClass};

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
