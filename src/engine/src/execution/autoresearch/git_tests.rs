use super::{deviations, parse_status};

#[test]
fn status_lists_both_names_of_a_rename() {
  assert_eq!(
    parse_status(" M src/a.rs\0R  new.rs\0old.rs\0?? bench/x\0?? old.rs\0").unwrap(),
    vec!["src/a.rs", "new.rs", "old.rs", "bench/x"]
  );
}

#[test]
fn deviations_are_outside_scope_or_off_limits() {
  let changed = vec![
    "src/a.rs".to_owned(),
    "docs/x.md".to_owned(),
    "src/gen/b.rs".to_owned(),
  ];
  assert_eq!(
    deviations(&changed, &["./src/".to_owned()], &["src/gen".to_owned()]),
    vec!["docs/x.md", "src/gen/b.rs"]
  );
  assert_eq!(deviations(&changed, &[], &[]), Vec::<String>::new());
}
