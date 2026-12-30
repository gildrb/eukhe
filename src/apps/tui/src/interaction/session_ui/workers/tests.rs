use serde_json::{json, Value};

use super::{after_key, PaneKey, WorkerRevision};
use crate::agents::worker_pane::PaneMode;

#[test]
fn pane_keys_move_between_hidden_docked_and_full() {
  let modes = [PaneMode::Hidden, PaneMode::Docked, PaneMode::Full];
  assert_eq!(
    modes.map(|mode| (
      after_key(mode, PaneKey::Toggle),
      after_key(mode, PaneKey::Full)
    )),
    [
      (PaneMode::Docked, PaneMode::Full),
      (PaneMode::Hidden, PaneMode::Full),
      (PaneMode::Hidden, PaneMode::Docked),
    ]
  );
}

fn row(main: &str, state: &str) -> Value {
  json!({
    "agentId": main,
    "summary": {
      "activeSessionId": main,
      "workers": [{"activeSessionId": "w1", "sessionId": "child", "name": "worker", "state": state}]
    }
  })
}

#[test]
fn delayed_pause_read_cannot_replace_a_newer_observation_or_resume() {
  let mut revision = WorkerRevision::default();
  let pause = revision.advance();
  let mut roster = vec![row("main", "paused"), row("other", "idle")];
  let resume = revision.advance();
  assert!(revision.reconcile(
    resume,
    "main",
    &mut roster,
    vec![row("other", "paused"), row("main", "running")],
  ));
  assert!(!revision.reconcile(pause, "main", &mut roster, vec![row("main", "paused")]));
  assert_eq!(roster, [row("main", "running"), row("other", "idle")]);

  for resync in [false, true] {
    let pending = revision.advance();
    let updated = vec![row("main", "idle"), row("other", "running")];
    assert!(revision.apply_delta("main", &mut roster, updated.clone(), vec![], resync));
    assert!(!revision.reconcile(pending, "main", &mut roster, vec![row("main", "paused")]));
    assert_eq!(roster, updated);
  }
}

#[test]
fn missing_owner_clears_only_its_row_and_late_reads_cannot_restore_it() {
  let mut revision = WorkerRevision::default();
  let mut roster = vec![row("main", "paused"), row("other", "running")];
  let requested = revision.advance();
  assert!(revision.reconcile(requested, "main", &mut roster, vec![row("other", "idle")]));
  assert!(!revision.reconcile(requested, "main", &mut roster, vec![row("main", "paused")]));
  assert_eq!(roster, [row("other", "running")]);
  let pending = revision.advance();
  assert!(revision.apply_delta("other", &mut roster, vec![], vec![], true));
  assert!(!revision.reconcile(pending, "other", &mut roster, vec![row("other", "paused")]));
  assert_eq!(roster, [] as [serde_json::Value; 0]);
}

#[test]
fn owner_replacement_invalidates_a_read_but_unrelated_activity_does_not() {
  let mut revision = WorkerRevision::default();
  let mut roster = vec![row("main", "running")];
  let pending = revision.advance();
  assert!(!revision.apply_delta(
    "main",
    &mut roster,
    vec![row("other", "idle")],
    vec![],
    false
  ));
  assert!(revision.reconcile(pending, "main", &mut roster, vec![row("main", "paused")]));
  assert_eq!(roster, [row("main", "paused"), row("other", "idle")]);

  let pending = revision.advance();
  let mut replacement = row("new", "running");
  replacement["agentId"] = json!("main");
  assert!(revision.apply_delta(
    "main",
    &mut roster,
    vec![replacement.clone()],
    vec![],
    false
  ));
  assert!(!revision.reconcile(pending, "new", &mut roster, vec![row("main", "paused")]));
  assert_eq!(roster, [replacement, row("other", "idle")]);
}
