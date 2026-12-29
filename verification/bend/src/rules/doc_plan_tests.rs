use super::{content, publishes, Change, Content, Loaded, Plan};

#[test]
fn the_codec_carries_each_question_through_the_core() {
  let migrated = Loaded {
    stored: 1,
    version: 2,
    staged: false,
  };
  assert_eq!(content(migrated).unwrap(), Content::Base);
  let quiet = Plan {
    retire: false,
    change: Change::Loaded,
    writes: false,
  };
  assert!(!publishes(quiet).unwrap());
}
