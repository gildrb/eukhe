use super::{lift, Arg, Lift, StoredCall};

/// The shipped table: a zoom@1 call (before 9695afec6) lifts to zoom@2
/// with its arguments as stored; current, foreign and never-existing
/// revs are answered as such, each in its call's place.
#[test]
fn the_core_lifts_a_transcript() {
  let calls = [
    StoredCall {
      family: "zoom",
      rev: "1",
      keys: vec!["i", "id", "n"],
    },
    StoredCall {
      family: "edit",
      rev: "hl.1",
      keys: vec!["i", "input"],
    },
    StoredCall {
      family: "mcp",
      rev: "1",
      keys: vec![],
    },
    StoredCall {
      family: "zoom",
      rev: "0",
      keys: vec!["id"],
    },
  ];
  let kept = |index: usize, key: &str| Arg::Kept {
    index,
    key: key.to_string(),
  };
  assert_eq!(
    lift(&calls),
    vec![
      Lift::Lifted {
        rev: "2".to_string(),
        args: vec![kept(0, "i"), kept(1, "id"), kept(2, "n")],
        receipts: vec![],
      },
      Lift::Current,
      Lift::Unknown,
      Lift::Stranded,
    ]
  );
}
