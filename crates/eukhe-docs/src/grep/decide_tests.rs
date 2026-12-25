use super::*;

/// The scope and the walk come from the compiled core.
#[test]
fn the_scope_and_the_walk_come_from_the_core() {
  assert_eq!(
    scope(1, 1, 7, None),
    Scope {
      multi: true,
      per_file: 20,
      skip: 7,
      window: 20
    }
  );
  let mut walk = Walk::open(scope(1, 0, 7, Some(2)), 30, 2, 100);
  assert_eq!(walk.ask(&[]), Ask::Fetch(31));
  assert_eq!(
    walk.opened(25, false),
    Said {
      class: Class::Shown,
      cut: false,
      partial: false,
      kept: 25
    }
  );
  assert_eq!(walk.ask(&[]), Ask::Fetch(6));
}
