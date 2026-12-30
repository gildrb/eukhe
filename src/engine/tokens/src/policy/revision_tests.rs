use super::*;

#[test]
fn parses_explicit_revisions() {
  assert_eq!(parse_revision("4.6"), Some([4, 6, 0]));
  assert_eq!(parse_revision("4-6-1"), Some([4, 6, 1]));
  assert_eq!(parse_revision("255"), Some([255, 0, 0]));
  assert_eq!(parse_revision("256"), None);
  assert_eq!(parse_revision("1.2.3.4"), None);
  assert_eq!(parse_revision("4."), None);
  assert_eq!(parse_revision(""), None);
  assert_eq!(parse_revision("v4"), None);
}

#[test]
fn extracts_leading_revisions_and_skips_size_tokens() {
  assert_eq!(parse_revision_prefix("4-6-turbo"), Some([4, 6, 0]));
  assert_eq!(parse_revision_prefix("4.7"), Some([4, 7, 0]));
  assert_eq!(parse_revision_prefix("45"), Some([45, 0, 0]));
  assert_eq!(parse_revision_prefix("3-32b"), Some([3, 0, 0]));
  assert_eq!(parse_revision_prefix("3.3-70b"), Some([3, 3, 0]));
  assert_eq!(parse_revision_prefix("32b"), None);
  assert_eq!(parse_revision_prefix("5-20250929"), Some([5, 0, 0]));
  assert_eq!(parse_revision_prefix("4-5-20251001-v1:0"), Some([4, 5, 0]));
  assert_eq!(parse_revision_prefix("1.2.3.4"), Some([1, 2, 3]));
  assert_eq!(parse_revision_prefix("4-"), Some([4, 0, 0]));
  assert_eq!(parse_revision_prefix("x"), None);
}

#[test]
fn checks_constraint_conjunctions() {
  let range = [
    RevisionTerm::AtLeast([4, 6, 0]),
    RevisionTerm::AtMost([4, 20, 0]),
  ];
  assert!(revision_satisfies([4, 6, 0], &range));
  assert!(revision_satisfies([4, 20, 0], &range));
  assert!(!revision_satisfies([4, 5, 9], &range));
  assert!(!revision_satisfies([4, 21, 0], &range));
  assert!(revision_satisfies(
    [5, 5, 0],
    &[RevisionTerm::Equal([5, 5, 0])]
  ));
  assert!(!revision_satisfies(
    [5, 4, 0],
    &[RevisionTerm::Below([5, 4, 0])]
  ));
}
