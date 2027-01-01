use super::*;
use crate::transcript::chat::{AssistantMessage, MessageBlock};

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

fn user(view: &mut AgentView, text: &str) {
  view.editor.add_to_history(text);
  view.push_entry(ChatEntry::User { text: text.into() });
}

fn reply(view: &mut AgentView, answer: &str) {
  view.push_entry(ChatEntry::Assistant(Box::new(AssistantMessage {
    blocks: vec![MessageBlock::Text(answer.into())],
    has_tool_calls: false,
    streaming: false,
    error: None,
    aborted: false,
  })));
}

#[test]
fn latest_retained_transition_is_only_inserted_on_tab() {
  let mut view = view();
  for text in ["調べて", "詳しく説明して", "調べて", "修正して", "調べて"] {
    user(&mut view, text);
    reply(&mut view, "完了しました。");
  }
  assert!(FollowUp::default().predict(&mut view, |_, _| unreachable!()));
  assert!(view.render_dock(80).iter().any(|line| line
    .iter()
    .map(|span| span.content.as_str())
    .collect::<String>()
    .contains("修正して")));
  assert!(view.editor.is_empty());
  view.editor.handle_input("tab");
  assert_eq!(view.editor.get_text(), "修正して");
}

#[test]
fn answers_do_not_supply_consent_or_commands() {
  for answer in [
    "Fixed the parser. Would you like me to add regression tests?",
    "Want me to run the tests?",
    "Should I commit these changes?",
    "Shall I remove the directory?",
    "All done.",
    "Should I continue?",
    "Should I explain this or fix it?",
    "Should I run `cargo test`?",
  ] {
    let mut view = view();
    view.push_entry(ChatEntry::User {
      text: "Review the changes".into(),
    });
    reply(&mut view, answer);
    assert!(!FollowUp::default().predict(&mut view, |_, _| None));
    assert_eq!(view.editor.prediction_hint(), None, "{answer}");
    assert!(view.editor.is_empty());
  }
}

#[test]
fn filtered_prompts_and_commands_break_adjacency_on_restore() {
  for barrier in [
    ChatEntry::User {
      text: "!echo cardinal".into(),
    },
    ChatEntry::SlashCommand {
      text: "/model".into(),
    },
  ] {
    let mut view = view();
    user(&mut view, "Revisa");
    view.push_entry(barrier);
    user(&mut view, "Corrige");
    user(&mut view, "Revisa");
    reply(&mut view, "Listo");
    view
      .editor
      .restore_prompt_history(view.chat.iter().rev().filter_map(|row| {
        if let ChatEntry::User { text } = row {
          Some(text.as_str())
        } else {
          None
        }
      }));
    assert!(!FollowUp::default().predict(&mut view, |_, _| None));
    assert_eq!(view.editor.prediction_hint(), None);
  }
}

#[test]
fn neither_unretained_nor_unsafe_history_is_evidence() {
  for (source, next, clear) in [
    ("Revisa", "Corrige", true),
    ("Revisa", "Primero\nDespués", false),
    ("Revisa", "/quit", false),
    ("Revisa", "Revisa", false),
  ] {
    let mut view = view();
    user(&mut view, source);
    user(&mut view, next);
    if clear {
      view.editor.clear_history();
    }
    user(&mut view, source);
    reply(&mut view, "Listo");
    assert!(!FollowUp::default().predict(&mut view, |_, _| None));
    assert_eq!(view.editor.prediction_hint(), None, "{source} -> {next}");
  }
}

#[tokio::test]
async fn model_gets_only_a_complete_eligible_exchange() {
  let mut view = view();
  let mut follow = FollowUp::default();
  let prompt = "説明して".repeat(50);
  let answer = "確認しました".repeat(60);
  user(&mut view, &prompt);
  reply(&mut view, &answer);
  assert!(follow.ready(1, false, 0, &view));
  assert!(!follow.predict(&mut view, |question, reply| {
    assert_eq!(question, prompt);
    assert_eq!(reply, answer);
    Some(Box::pin(async { Some("詳しく教えて".into()) }))
  }));
  assert!(matches!(follow.pending, Pending::Predicting(_)));
  follow.receive().await;
  assert!(follow.ready(1, false, 0, &view));
  assert!(follow.predict(&mut view, |_, _| unreachable!()));
  assert_eq!(
    view.editor.prediction_hint().as_deref(),
    Some("詳しく教えて")
  );
  assert!(view.editor.is_empty());
}

#[test]
fn unsafe_model_context_is_not_clipped_into_safe_looking_text() {
  for (question, answer) in [("!echo cardinal", "Listo"), ("Revisa", "!echo cardinal")] {
    let mut view = view();
    user(&mut view, question);
    reply(&mut view, answer);
    assert!(!FollowUp::default().predict(&mut view, |_, _| unreachable!()));
  }
}

#[test]
fn new_work_invalidates_even_a_deferred_answer() {
  let mut view = view();
  let mut follow = FollowUp::default();
  assert!(!follow.ready(1, false, 1, &view));
  view.queued.starting = Some("next prompt".into());
  assert!(!follow.ready(1, false, 1, &view));
  view.queued.starting = None;
  assert!(!follow.ready(1, false, 0, &view));
  assert!(!follow.ready(2, false, 1, &view));
  user(&mut view, "another prompt");
  assert!(!follow.ready(2, false, 0, &view));
}

#[tokio::test]
async fn in_flight_predictions_survive_idle_ticks_not_new_work() {
  let mut view = view();
  let mut follow = FollowUp::default();
  user(&mut view, "Review the patch");
  reply(&mut view, "The patch applies");
  assert!(follow.ready(1, false, 0, &view));
  assert!(!follow.predict(&mut view, |_, _| {
    Some(Box::pin(async { Some("Check the tests".into()) }))
  }));
  assert!(!follow.ready(1, false, 0, &view));
  follow.receive().await;
  view.chat.pop();
  reply(&mut view, "The patch has conflicts");
  assert!(follow.ready(1, false, 0, &view));
  assert!(!follow.predict(&mut view, |_, _| unreachable!()));
  assert_eq!(view.editor.prediction_hint(), None);
  assert!(!follow.ready(1, false, 0, &view));
  assert!(follow.ready(2, false, 0, &view));
  follow.pending = Pending::Predicting(Box::pin(std::future::pending()));
  view.queued.starting = Some("next prompt".to_owned());
  assert!(!follow.ready(2, false, 0, &view));
  assert!(matches!(follow.pending, Pending::Idle));
}
