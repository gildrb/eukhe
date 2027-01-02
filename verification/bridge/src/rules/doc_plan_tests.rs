use super::{content, publishes, Change, Content, Loaded, Plan};

#[test]
fn loaded_documents_publish_migrations_and_staged_writes_only() -> Result<(), crate::Error> {
  for (stored, staged, expected) in [
    (16, false, Content::Base),
    (16, true, Content::Base),
    (17, false, Content::Kept),
    (17, true, Content::Delta),
    (18, false, Content::Kept),
    (18, true, Content::Delta),
  ] {
    let written = content(Loaded {
      stored,
      version: 17,
      staged,
    })?;
    assert_eq!(written, expected, "stored={stored}, staged={staged}");
    let plan = Plan {
      retire: false,
      change: Change::Loaded,
      writes: written != Content::Kept,
    };
    assert_eq!(publishes(plan)?, expected != Content::Kept);
  }
  Ok(())
}

#[test]
fn retirement_and_creation_publish_even_without_a_write() -> Result<(), crate::Error> {
  let quiet = Plan {
    retire: false,
    change: Change::Loaded,
    writes: false,
  };
  assert!(publishes(Plan {
    retire: true,
    ..quiet
  })?);
  assert!(publishes(Plan {
    change: Change::Created,
    ..quiet
  })?);
  Ok(())
}
