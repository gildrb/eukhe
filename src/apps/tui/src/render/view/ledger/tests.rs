use super::*;

/// The core's reply replaces the blocks after the committed prefix,
/// which stays in Rust: a flush commits the final prefix and stops at
/// the first active block, and the range names the ids it committed.
#[test]
fn a_flush_commits_up_to_the_first_active_block() {
  let mut ledger = Ledger::default();
  let committed = ledger.apply(&[
    Event::Open,
    Event::Open,
    Event::Open,
    Event::Finish(0),
    Event::Finish(2),
    Event::Flush,
  ]);
  assert_eq!(committed, 0..1);
  assert_eq!(ledger.apply(&[Event::Finish(0)]), 1..1);
  assert_eq!(
    ledger,
    Ledger {
      committed: 1,
      pending: vec![Phase::Active, Phase::Final],
      width: 0,
    }
  );
  assert_eq!(ledger.apply(&[Event::Finish(1), Event::Flush]), 1..3);
  assert_eq!(ledger.committed(), 3);
}

#[test]
fn history_flush_resumes_at_the_first_live_entry_after_truncation() {
  let mut ledger = Ledger::default();
  assert_eq!(ledger.flush_frame(120, 21, 17), 0..17);
  assert_eq!(ledger.pending, [Phase::Active; 4]);
  ledger.truncate(19);
  assert_eq!(ledger.flush_frame(80, 31, 30), 17..30);
  assert_eq!(ledger.width(), 80);
  assert_eq!(ledger.pending, [Phase::Active]);
  ledger.truncate(13);
  assert_eq!(ledger.flush_frame(80, 15, 15), 13..15);
  assert_eq!(ledger.pending, []);
}
