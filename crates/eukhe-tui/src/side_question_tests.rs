use super::*;

fn turn(id: &str, status: &str, answer: &str) -> SideQuestionTurn {
  SideQuestionTurn {
    id: id.to_string(),
    question: format!("question {id}"),
    answer: answer.to_string(),
    status: TurnStatus::parse(status),
    error_message: None,
    local: false,
  }
}

#[test]
fn local_notices_never_seed_follow_ups() {
  let mut pane = SideQuestionPane::default();
  pane.upsert(turn("a", "complete", "answered"));
  pane.turns.push(SideQuestionTurn {
    id: "side-notice-1".to_string(),
    question: "/tree".to_string(),
    answer: "Slash commands are not available...".to_string(),
    status: TurnStatus::Complete,
    error_message: None,
    local: true,
  });
  assert_eq!(
    pane.seed_turns(),
    vec![("question a".into(), "answered".into())]
  );
}

#[test]
fn a_pane_bash_run_keeps_the_hint_cancelled_and_seeds_follow_ups() {
  let mut pane = SideQuestionPane::default();
  pane.upsert(turn("a", "complete", "done"));
  assert!(!pane.running());
  // A running pane bash run owns the hint's cancel affordance.
  let bash = PaneBash::new_running("echo pane", true).append_output("hi\n");
  pane.bash = Some(bash);
  assert!(pane.running());
  assert!(pane.active_turn().is_none());
  // The finished run renders its rows and seeds the follow-up list
  // without joining the pane's turns.
  let bash = pane
    .bash
    .take()
    .unwrap()
    .complete(Some(0), false, None, None);
  pane.bash = Some(bash);
  assert!(!pane.running());
  pane
    .extra_seeds
    .push(("!echo pane".into(), "```\nhi\n```".into()));
  assert_eq!(
    pane.seed_turns(),
    vec![
      ("question a".into(), "done".into()),
      ("!echo pane".into(), "```\nhi\n```".into()),
    ]
  );
}

#[test]
fn running_hint_follows_any_running_turn() {
  let mut pane = SideQuestionPane::default();
  pane.upsert(turn("a", "complete", "done"));
  assert!(!pane.running());
  pane.upsert(turn("b", "running", ""));
  assert!(pane.running());
  assert_eq!(pane.active_turn().unwrap().id, "b");
}

