use super::*;

#[test]
fn diff_takes_no_word_or_all() {
  assert_eq!(
    ["", " all ", "ALL", "since"].map(diff_scope),
    [
      Some(DiffScope::Turn),
      Some(DiffScope::All),
      Some(DiffScope::All),
      None
    ]
  );
}
