use super::*;

fn action(
  sends: u32,
  dedups: bool,
  resends: u32,
  attempt: u64,
  max_retries: u32,
  mode: Mode,
) -> Action {
  decide(sends, dedups, resends, attempt, max_retries, mode).unwrap()
}

/// A request to a provider that drops every repeat of its key goes
/// out once, then again after each restart that found it sent and
/// unanswered, `resends` times; the next restart ends it unknown
/// (spec O7).
#[test]
fn a_deduplicated_request_goes_out_again_at_most_its_resends() {
  let sent = |sends, resends| action(sends, true, resends, 0, 0, Mode::Resume);
  assert_eq!(
    [sent(0, 2), sent(1, 2), sent(2, 2), sent(3, 2), sent(4, 2)],
    [
      Action::Go,
      Action::Go,
      Action::Go,
      Action::Retry {
        cut: Cut::Capped,
        next: 1
      },
      Action::Retry {
        cut: Cut::Capped,
        next: 1
      }
    ]
  );
  assert_eq!(
    [sent(0, 0), sent(1, 0), sent(1, 5), sent(6, 5)],
    [
      Action::Go,
      Action::Retry {
        cut: Cut::Capped,
        next: 1
      },
      Action::Go,
      Action::Retry {
        cut: Cut::Capped,
        next: 1
      }
    ]
  );
}

/// A request to a provider that declares no deduplication goes out
/// once: a restart that found it sent ends it unknown, whatever the
/// resends (spec O7, sr01).
#[test]
fn an_undeclared_request_goes_out_once() {
  let sent = |sends, resends| action(sends, false, resends, 0, 0, Mode::Resume);
  assert_eq!(
    [sent(0, 2), sent(1, 2), sent(1, 9), sent(2, 9)],
    [
      Action::Go,
      Action::Retry {
        cut: Cut::Undeclared,
        next: 1
      },
      Action::Retry {
        cut: Cut::Undeclared,
        next: 1
      },
      Action::Retry {
        cut: Cut::Undeclared,
        next: 1
      }
    ]
  );
}

/// A stopped run sends nothing: an unsent request is reported unsent, a
/// sent one unknown, whatever the resends left (spec O4, O5).
#[test]
fn a_stopped_run_sends_nothing() {
  for dedups in [false, true] {
    let stopped = |sends, resends| action(sends, dedups, resends, 0, 0, Mode::Stop);
    assert_eq!(
      [stopped(0, 2), stopped(1, 2), stopped(3, 2), stopped(1, 0)],
      [
        Action::Silent,
        Action::End { cut: Cut::Stopped },
        Action::End { cut: Cut::Stopped },
        Action::End { cut: Cut::Stopped }
      ]
    );
  }
}

/// The retry bound is part of the owner decision: while the current
/// attempt is within `retry.maxRetries`, a cut request moves to the next
/// attempt; past it, the owner ends the run with the cut reason.
#[test]
fn a_cut_request_retries_only_within_the_retry_bound() {
  assert_eq!(
    [
      action(1, false, 0, 0, 0, Mode::Resume),
      action(1, false, 0, 1, 0, Mode::Resume),
      action(1, false, 0, 1, 2, Mode::Resume),
      action(1, false, 0, 2, 2, Mode::Resume),
      action(1, false, 0, 3, 2, Mode::Resume),
    ],
    [
      Action::Retry {
        cut: Cut::Undeclared,
        next: 1
      },
      Action::End {
        cut: Cut::Undeclared
      },
      Action::Retry {
        cut: Cut::Undeclared,
        next: 2
      },
      Action::Retry {
        cut: Cut::Undeclared,
        next: 3
      },
      Action::End {
        cut: Cut::Undeclared
      }
    ]
  );
}

/// Every send of one request carries one key; another request (another
/// attempt, generation or provider session) another key.
#[test]
fn one_key_per_request() {
  let task = TaskId::from_number(7);
  let first = key("session-a", task, 1);
  assert_eq!(first, key("session-a", task, 1));
  let others = [
    key("session-a", task, 2),
    key("session-a", TaskId::from_number(8), 1),
    key("session-b", task, 1),
  ];
  assert!(others.iter().all(|other| *other != first), "{others:?}");
}
