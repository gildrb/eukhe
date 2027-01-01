use super::*;

#[test]
fn history_follows_the_most_recent_matching_transition() {
  let history = ["test", "review it", "test", "fix it", "test"].map(str::to_owned);
  assert_eq!(continuation(&history, "test").as_deref(), Some("review it"));
  assert_eq!(continuation(&history, "unrelated"), None);
  assert_eq!(clean("one\ntwo"), None);
  assert_eq!(clean("<next>"), None);
  assert_eq!(tail("日本語", 5), "語");
}

fn view() -> AgentView {
  AgentView::new(crate::preferences::theme::Theme::builtin(
    "forge",
    crate::preferences::theme::ColorMode::TrueColor,
  ))
}

#[test]
fn a_late_ack_releases_the_answer_exactly_once() {
  let view = view();
  let mut follow = FollowUp::default();
  assert!(!follow.ready(0, true, 1, &view));
  assert!(!follow.ready(1, false, 1, &view));
  assert!(!follow.ready(1, false, 1, &view));
  assert!(follow.ready(1, false, 0, &view));
  assert!(!follow.ready(1, false, 0, &view));
  assert!(follow.ready(2, false, 0, &view));
}

#[test]
fn draft_or_cancellation_invalidates_the_deferred_answer() {
  let mut view = view();
  let mut follow = FollowUp::default();
  assert!(!follow.ready(1, false, 1, &view));
  follow.cancel();
  assert!(!follow.ready(1, false, 0, &view));
  assert!(!follow.ready(2, false, 1, &view));
  view.editor.set_text("my draft");
  assert!(!follow.ready(2, false, 0, &view));
  view.editor.set_text("");
  assert!(!follow.ready(2, false, 0, &view));
}

#[test]
fn a_specific_offer_is_visible_before_acceptance_without_a_model() {
  use crate::transcript::chat::{AssistantMessage, MessageBlock};

  let mut view = view();
  let answer = "Fixed the parser. Would you like me to add regression tests?";
  view.push_entry(ChatEntry::User {
    text: "Fix the parser".into(),
  });
  view.push_entry(ChatEntry::Assistant(Box::new(AssistantMessage {
    blocks: vec![MessageBlock::Text(answer.into())],
    has_tool_calls: false,
    streaming: false,
    error: None,
    aborted: false,
  })));
  assert!(FollowUp::default().predict(&mut view, None));
  assert!(view.render_dock(80).iter().any(|line| line
    .iter()
    .map(|span| span.content.as_str())
    .collect::<String>()
    .contains("Add regression tests")));
  assert!(view.editor.is_empty());
  view.editor.handle_input("tab");
  assert_eq!(view.editor.get_text(), "Add regression tests");
}

#[test]
fn no_filler_or_implicit_choice() {
  for ambiguous in [
    "All done.",
    "Should I continue?",
    "Should I explain this or fix it?",
    "Should I run `cargo test`?",
  ] {
    assert_eq!(offered_action(ambiguous), None);
  }
}

#[tokio::test]
async fn in_flight_predictions_survive_idle_ticks_not_new_work() {
  let mut view = view();
  let mut follow = FollowUp::default();
  assert!(follow.ready(1, false, 0, &view));
  follow.pending = Pending::Predicting(Box::pin(async { Some("Check the tests".into()) }));
  assert!(!follow.ready(1, false, 0, &view));
  assert_eq!(follow.receive().await.as_deref(), Some("Check the tests"));
  assert!(!follow.ready(1, false, 0, &view));
  assert!(follow.ready(2, false, 0, &view));
  follow.pending = Pending::Predicting(Box::pin(std::future::pending()));
  view.queued.starting = Some("next prompt".to_owned());
  assert!(!follow.ready(2, false, 0, &view));
  assert!(matches!(follow.pending, Pending::Idle));
}
