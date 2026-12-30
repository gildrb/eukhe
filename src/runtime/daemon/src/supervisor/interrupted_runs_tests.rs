use serde_json::json;

use super::{GaveUp, InterruptedRun, InterruptedRuns};

/// A declaration rides every reopen of its session until one reports
/// it persisted; a reopen that failed, or one that carried an older
/// declaration, retires nothing.
#[test]
fn a_declaration_rides_each_reopen_until_one_persists_it() {
  let runs = InterruptedRuns::default();
  assert_eq!(runs.payload_for("/s/a.jsonl"), None);
  runs.declare(
    "/s/a.jsonl",
    InterruptedRun::Unresponsive { after_ms: 60_000 },
  );
  let first = runs.payload_for("/s/a.jsonl").expect("declared");
  assert_eq!(
    first["cause"],
    "The session worker stopped responding for 60s"
  );
  assert_eq!(runs.payload_for("/s/b.jsonl"), None);
  runs.settle(
    "/s/a.jsonl",
    "a",
    &first,
    Some(&json!({ "interruptedRunPersisted": false })),
  );
  assert_eq!(runs.payload_for("/s/a.jsonl"), Some(first.clone()));
  runs.declare("/s/a.jsonl", InterruptedRun::CrashLoop { failures: 6 });
  let second = runs.payload_for("/s/a.jsonl").expect("redeclared");
  runs.settle(
    "/s/a.jsonl",
    "a",
    &first,
    Some(&json!({ "interruptedRunPersisted": true })),
  );
  assert_eq!(runs.payload_for("/s/a.jsonl"), Some(second.clone()));
  runs.settle(
    "/s/a.jsonl",
    "a",
    &second,
    Some(&json!({ "interruptedRunPersisted": true })),
  );
  assert_eq!(runs.payload_for("/s/a.jsonl"), None);
}

/// A crash loop relaunches its worker by itself; it is given up only
/// when the last relaunch never opened the session, or when the last
/// reopen ended the turn at the cap and no run started since.
#[test]
fn a_crash_loop_relaunches_until_its_relaunch_fails_or_its_turn_ends() {
  let runs = InterruptedRuns::default();
  let crash = InterruptedRun::CrashLoop { failures: 6 };
  let settle = |ended: bool| {
    let payload = runs.payload_for("/s/a.jsonl").expect("declared");
    runs.settle(
      "/s/a.jsonl",
      "a",
      &payload,
      Some(&json!({ "interruptedRunPersisted": true, "interruptedRunEnded": ended })),
    );
  };
  let first = runs.give_up("/s/a.jsonl", crash);
  let unsettled = runs.give_up("/s/a.jsonl", crash);
  settle(false);
  let continued = runs.give_up("/s/a.jsonl", crash);
  settle(true);
  let ended = runs.give_up("/s/a.jsonl", crash);
  settle(true);
  runs.run_started("other");
  let other_run = runs.give_up("/s/a.jsonl", crash);
  settle(true);
  runs.run_started("a");
  let next_run = runs.give_up("/s/a.jsonl", crash);
  assert_eq!(
    [first, unsettled, continued, ended, other_run, next_run],
    [
      GaveUp::Relaunch,
      GaveUp::Retire,
      GaveUp::Relaunch,
      GaveUp::Retire,
      GaveUp::Retire,
      GaveUp::Relaunch,
    ]
  );
}
