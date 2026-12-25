use super::*;
use eukhe_types::loop_mode::{LoopCheck, LoopEnd, LoopState};

/// The clock of the table.
const NOW: u64 = 1_000_000;

fn status(phase: LoopPhase) -> LoopStatus {
  LoopStatus {
    state: LoopState {
      phase,
      iteration: 3,
      prompt: "fix it".to_string(),
      ..LoopState::default()
    },
    ..LoopStatus::default()
  }
}

fn counted(phase: LoopPhase, remaining: u64, iterations: u64) -> LoopStatus {
  let mut status = status(phase);
  status.state.remaining = Some(remaining);
  status.limit = Some(LoopLimit::Iterations { iterations });
  status
}

fn timed(left_ms: u64) -> LoopStatus {
  let mut status = status(LoopPhase::Turn);
  status.state.deadline_ms = Some(NOW + left_ms);
  status.limit = Some(LoopLimit::Duration {
    duration_ms: 7_200_000,
  });
  status
}

fn conditioned(phase: LoopPhase, command: &str, until: bool) -> LoopStatus {
  let mut status = status(phase);
  status.state.condition = Some(LoopCondition {
    command: command.to_string(),
    until,
    stated: false,
  });
  status
}

fn stated(evidence: LoopEvidence) -> LoopStatus {
  let mut status = status(LoopPhase::Turn);
  status.state.condition = Some(LoopCondition {
    command: "the tests pass".to_string(),
    until: true,
    stated: true,
  });
  status.state.last_check = Some(LoopCheck {
    iteration: 2,
    evidence,
  });
  status
}

fn checked(evidence: LoopEvidence) -> LoopStatus {
  let mut status = conditioned(LoopPhase::Turn, "test -f done", true);
  status.state.last_check = Some(LoopCheck {
    iteration: 2,
    evidence,
  });
  status
}

fn label(text: &str) -> Option<LoopLabel> {
  Some(LoopLabel {
    text: text.to_string(),
    paused: false,
  })
}

/// One row per phase, limit shape, condition shape and last check.
#[test]
fn the_label_table() {
  let mut full = counted(LoopPhase::Turn, 7, 10);
  full.state.condition = Some(LoopCondition {
    command: "test -f done".to_string(),
    until: true,
    stated: false,
  });
  full.state.last_check = Some(LoopCheck {
    iteration: 2,
    evidence: LoopEvidence::Exited { code: 1 },
  });
  let overdue = {
    let mut status = timed(0);
    status.state.deadline_ms = Some(NOW - 5_000);
    status
  };
  let table = [
    // No loop, or one that ended: no label.
    (status(LoopPhase::Off), None),
    (
      status(LoopPhase::Ended {
        end: LoopEnd::Satisfied,
      }),
      None,
    ),
    // The phases.
    (status(LoopPhase::Armed), label("Loop: next prompt repeats")),
    (status(LoopPhase::Turn), label("Loop running")),
    (status(LoopPhase::Judging), label("Loop checking")),
    (
      status(LoopPhase::Paused),
      Some(LoopLabel {
        text: "Loop paused".to_string(),
        paused: true,
      }),
    ),
    // An iteration limit: remaining of initial.
    (
      counted(LoopPhase::Armed, 10, 10),
      label("Loop: next prompt repeats 10/10"),
    ),
    (counted(LoopPhase::Turn, 7, 10), label("Loop running 7/10")),
    // A duration: the time left, a started second counted whole.
    (timed(7_500_000), label("Loop running 2h5m left")),
    (timed(7_200_000), label("Loop running 2h left")),
    (timed(330_000), label("Loop running 5m30s left")),
    (timed(300_000), label("Loop running 5m left")),
    (timed(41_001), label("Loop running 42s left")),
    (overdue, label("Loop running 0s left")),
    // The condition, by polarity; a long command is cut and a
    // multi-line one reads on one line.
    (
      conditioned(LoopPhase::Judging, "test -f done", true),
      label("Loop checking until: test -f done"),
    ),
    (
      conditioned(LoopPhase::Turn, "pgrep  -f\n\tserver", false),
      label("Loop running while: pgrep -f server"),
    ),
    (
      conditioned(
        LoopPhase::Turn,
        "cargo test --workspace --all-targets -- --nocapture",
        true,
      ),
      label("Loop running until: cargo test --workspace --all-t..."),
    ),
    // The last check.
    (
      checked(LoopEvidence::Exited { code: 1 }),
      label("Loop running until: test -f done last: exit 1"),
    ),
    (
      checked(LoopEvidence::NoStatus),
      label("Loop running until: test -f done last: no status"),
    ),
    (
      checked(LoopEvidence::TimedOut),
      label("Loop running until: test -f done last: timed out"),
    ),
    (
      checked(LoopEvidence::SpawnFailed),
      label("Loop running until: test -f done last: could not run"),
    ),
    (
      checked(LoopEvidence::Cancelled),
      label("Loop running until: test -f done last: cancelled"),
    ),
    // A stated condition: the judge's ruling.
    (
      stated(LoopEvidence::Ruled { met: false }),
      label("Loop running until (judged): the tests pass last: judged not met"),
    ),
    (
      stated(LoopEvidence::Ruled { met: true }),
      label("Loop running until (judged): the tests pass last: judged met"),
    ),
    (
      stated(LoopEvidence::Unruled),
      label("Loop running until (judged): the tests pass last: judge could not decide"),
    ),
    // Everything at once: limit, condition, last check.
    (
      full,
      label("Loop running 7/10 until: test -f done last: exit 1"),
    ),
  ];
  for (status, expected) in table {
    assert_eq!(tray_loop_label(&status, NOW), expected, "{status:?}");
  }
}

/// A `loop_update` replaces the status the label reads; the same
/// status again changes nothing; an attach seed is the baseline.
#[test]
fn an_update_replaces_the_status() {
  let mut view = LoopView::default();
  assert_eq!(tray_loop_label(&view.status, NOW), None);
  assert!(!view.apply_update(LoopStatus::default()));

  let running = counted(LoopPhase::Turn, 7, 10);
  assert!(view.apply_update(running.clone()));
  assert_eq!(view.status, running);
  assert_eq!(
    tray_loop_label(&view.status, NOW),
    label("Loop running 7/10")
  );
  assert!(!view.apply_update(running));

  let ended = status(LoopPhase::Ended {
    end: LoopEnd::OutOfTurns,
  });
  assert!(view.apply_update(ended.clone()));
  assert_eq!(view.status, ended);
  assert_eq!(tray_loop_label(&view.status, NOW), None);

  let paused = status(LoopPhase::Paused);
  view.seed(paused.clone());
  assert!(!view.apply_update(paused));
}
