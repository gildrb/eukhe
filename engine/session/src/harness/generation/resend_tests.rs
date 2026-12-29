use super::*;

/// A request to a provider that drops every repeat of its key goes
/// out once, then again after each restart that found it sent and
/// unanswered, `resends` times; the next restart ends it unknown
/// (spec O7).
#[test]
fn a_deduplicated_request_goes_out_again_at_most_its_resends() {
  let sent = |sends, resends| decide(sends, true, resends, Mode::Resume).unwrap();
  assert_eq!(
    [sent(0, 2), sent(1, 2), sent(2, 2), sent(3, 2), sent(4, 2)],
    [
      Send::Go,
      Send::Go,
      Send::Go,
      Send::Interrupted,
      Send::Interrupted
    ]
  );
  assert_eq!(
    [sent(0, 0), sent(1, 0), sent(1, 5), sent(6, 5)],
    [Send::Go, Send::Interrupted, Send::Go, Send::Interrupted]
  );
}

/// A request to a provider that declares no deduplication goes out
/// once: a restart that found it sent ends it unknown, whatever the
/// resends (spec O7, sr01).
#[test]
fn an_undeclared_request_goes_out_once() {
  let sent = |sends, resends| decide(sends, false, resends, Mode::Resume).unwrap();
  assert_eq!(
    [sent(0, 2), sent(1, 2), sent(1, 9), sent(2, 9)],
    [
      Send::Go,
      Send::Interrupted,
      Send::Interrupted,
      Send::Interrupted
    ]
  );
}

/// A stopped run sends nothing: an unsent request is reported unsent, a
/// sent one unknown, whatever the resends left (spec O4, O5).
#[test]
fn a_stopped_run_sends_nothing() {
  for dedups in [false, true] {
    let stopped = |sends, resends| decide(sends, dedups, resends, Mode::Stop).unwrap();
    assert_eq!(
      [stopped(0, 2), stopped(1, 2), stopped(3, 2), stopped(1, 0)],
      [
        Send::Unsent,
        Send::Interrupted,
        Send::Interrupted,
        Send::Interrupted
      ]
    );
  }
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
