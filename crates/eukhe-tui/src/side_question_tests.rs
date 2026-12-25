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
  let mut bash = PaneBash::new_running("echo pane", true);
  bash.output.push_str("hi\n");
  pane.bash = Some(bash);
  assert!(pane.running());
  assert!(pane.active_turn().is_none());
  // The finished run renders its rows and seeds the follow-up list
  // without joining the pane's turns.
  let mut bash = pane.bash.take().unwrap();
  bash.running = false;
  bash.exit_code = Some(0);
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
fn a_pane_bash_run_renders_header_output_and_status() {
  let theme = crate::theme::Theme::builtin("forge", crate::theme::ColorMode::Color256);
  let mut pane = SideQuestionPane::default();
  pane.upsert(turn("a", "complete", "the answer"));
  let mut bash = PaneBash::new_running("echo hi", true);
  bash.output = "hi\n".to_string();
  pane.bash = Some(bash);
  let rows = pane.render(&theme, 0, false, "Esc/Ctrl+C", 80);
  let text = |line: &crate::Line| -> String { line.iter().map(|s| s.content.as_str()).collect() };
  let joined: Vec<String> = rows.iter().map(&text).collect();
  assert!(
    joined.iter().any(|row| row.contains("$ echo hi")),
    "the bash header rendered: {joined:?}"
  );
  assert!(
    joined.iter().any(|row| row.contains("hi")),
    "the streamed output rendered: {joined:?}"
  );
  assert!(
    joined
      .iter()
      .any(|row| row.contains("Running... (Esc/Ctrl+C to cancel)")),
    "the running loader rendered: {joined:?}"
  );
  // A settled failing run shows its exit status instead.
  pane.bash.as_mut().unwrap().running = false;
  pane.bash.as_mut().unwrap().exit_code = Some(3);
  let joined: Vec<String> = pane
    .render(&theme, 0, false, "Esc/Ctrl+C", 80)
    .iter()
    .map(&text)
    .collect();
  assert!(
    joined.iter().any(|row| row.contains("(exit 3)")),
    "the exit status rendered: {joined:?}"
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

#[test]
fn render_places_the_btw_header_then_answer_then_hint() {
  let theme = crate::theme::Theme::builtin("forge", crate::theme::ColorMode::Color256);
  let mut pane = SideQuestionPane::default();
  pane.upsert(turn("a", "complete", "the answer"));
  let rows = pane.render(&theme, 0, false, "Esc/Ctrl+C", 80);
  let text = |line: &crate::Line| -> String { line.iter().map(|s| s.content.as_str()).collect() };
  let joined: Vec<String> = rows.iter().map(&text).collect();
  let first = joined
    .iter()
    .find(|row| row.contains("/btw"))
    .expect("the /btw header row");
  assert!(first.contains("question a"));
  assert!(joined.iter().any(|row| row.contains("the answer")));
  assert!(joined
    .iter()
    .any(|row| row.contains("reply to follow up - esc to return to session")));
  // A running turn swaps the hint.
  pane.upsert(turn("b", "running", ""));
  let rows = pane.render(&theme, 0, false, "Esc/Ctrl+C", 80);
  let joined: Vec<String> = rows.iter().map(&text).collect();
  assert!(joined
    .iter()
    .any(|row| row.contains("esc to cancel and return to session")));
  // The cancelled placeholder shows when no answer streamed.
  pane.upsert(SideQuestionTurn {
    status: TurnStatus::Cancelled,
    answer: String::new(),
    ..turn("b", "cancelled", "")
  });
  let rows = pane.render(&theme, 0, false, "Esc/Ctrl+C", 80);
  let joined: Vec<String> = rows.iter().map(&text).collect();
  assert!(joined.iter().any(|row| row.contains("Cancelled")));
}
