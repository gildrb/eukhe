use super::*;
use crate::input::editor::EditorEvent;

fn chat() -> Editor {
  let mut editor = Editor::new();
  editor.enable_predictions();
  editor
}

#[test]
fn empty_tab_accepts_without_a_menu_and_enter_submits_only_real_text() {
  let mut editor = chat();
  editor.set_prediction(Some("Continue".into()));
  editor.handle_input("tab");
  assert_eq!(editor.get_text(), "Continue");
  assert!(!editor.has_pending_autocomplete());
  editor.handle_input("ctrl+-");
  assert!(editor.is_empty());
  editor.handle_input("enter");
  assert!(matches!(
      editor.take_events().last(),
      Some(EditorEvent::Submitted(text)) if text.is_empty()
  ));
  assert_eq!(editor.ghost_hint(), None);
}

#[test]
fn a_parked_lookup_and_a_slash_menu_take_precedence() {
  let mut editor = chat();
  editor.set_prediction(Some("Continue".into()));
  editor.set_text("Con");
  editor.request_autocomplete(false, false);
  assert_eq!(editor.ghost_hint(), None);
  assert!(!editor.dismiss_prediction());
  editor.cancel_autocomplete();
  assert_eq!(editor.ghost_hint().as_deref(), Some("tinue"));
  editor.handle_input("ctrl+-");
  editor.handle_input("/");
  editor.materialize_autocomplete();
  assert!(editor.is_showing_autocomplete());
  assert!(!editor.dismiss_prediction());
  editor.handle_input("escape");
  assert!(!editor.is_showing_autocomplete());
  assert_eq!(editor.get_text(), "/");
  editor.handle_input("backspace");
  assert_eq!(editor.ghost_hint().as_deref(), Some("Continue"));
}

#[test]
fn follow_up_projects_only_an_exact_prefix_and_accepts_as_one_edit() {
  for key in ["tab", "right", "ctrl+f"] {
    let mut editor = chat();
    editor.set_prediction(Some("Run the tests".into()));
    assert_eq!(editor.ghost_hint().as_deref(), Some("Run the tests"));
    assert!(editor.is_empty());
    editor.handle_input("r");
    assert_eq!(editor.ghost_hint(), None);
    editor.handle_input("backspace");
    editor.handle_input("R");
    assert_eq!(editor.ghost_hint().as_deref(), Some("un the tests"));
    editor.take_events();
    editor.handle_input(key);
    assert!(matches!(
        editor.take_events().as_slice(),
        [EditorEvent::Changed(text)] if text == "Run the tests"
    ));
    assert_eq!(editor.ghost_hint(), None);
    editor.handle_input("ctrl+-");
    assert_eq!(editor.get_text(), "R");
    editor.handle_input("enter");
    assert!(matches!(
        editor.take_events().last(),
        Some(EditorEvent::Submitted(text)) if text == "R"
    ));
    assert_eq!(editor.ghost_hint(), None);
  }
}

#[test]
fn cancel_dismisses_the_follow_up_and_the_word_under_it_without_editing() {
  let mut editor = chat();
  editor.add_to_history("runner");
  editor.set_text("run");
  editor.set_prediction(Some("run tests".into()));
  assert_eq!(editor.ghost_hint().as_deref(), Some(" tests"));
  editor.take_events();
  editor.handle_input("escape");
  assert_eq!(editor.ghost_hint(), None);
  assert!(!editor.dismiss_prediction());
  assert!(editor.take_events().is_empty());
  editor.handle_input("n");
  assert_eq!(editor.ghost_hint().as_deref(), Some("er"));
  assert!(editor.dismiss_prediction());
  assert_eq!(editor.get_text(), "runn");
  assert_eq!(editor.ghost_hint(), None);
}

#[test]
fn selection_motion_and_history_keep_their_keys() {
  let mut editor = chat();
  editor.add_to_history("run");
  editor.set_prediction(Some("run tests".into()));
  editor.handle_input("up");
  assert_eq!(editor.ghost_hint(), None);
  editor.handle_input("right");
  assert_eq!(editor.get_text(), "run");
  editor.handle_input("down");
  assert_eq!(editor.ghost_hint().as_deref(), Some("run tests"));
  editor.set_text("run");
  editor.handle_input("left");
  assert_eq!(editor.ghost_hint(), None);
  editor.handle_input("shift+right");
  assert!(editor.has_selection());
  assert_eq!(editor.ghost_hint(), None);
  editor.handle_input("right");
  assert_eq!(editor.get_text(), "run");
  assert_eq!(editor.ghost_hint().as_deref(), Some(" tests"));
  editor.set_text("run\n");
  assert_eq!(editor.ghost_hint(), None);
}

#[test]
fn words_use_context_then_draft_frequency_and_recency() {
  let mut editor = chat();
  for text in [
    "document the interface",
    "test the integration",
    "internet access",
    "use internet",
    "interiors",
  ] {
    editor.add_to_history(text);
  }
  assert_eq!(editor.ghost_hint(), None);
  for (text, rest) in [
    ("Document the int", "erface"),
    ("the int", "egration"),
    ("INT", "ERNET"),
    ("internal and Int", "ernal"),
    ("révision\nrév", "ision"),
  ] {
    editor.set_text(text);
    assert_eq!(editor.ghost_hint().as_deref(), Some(rest), "{text}");
    editor.handle_input("tab");
    assert_eq!(editor.get_text(), format!("{text}{rest}"));
    editor.handle_input("ctrl+-");
    assert_eq!(editor.get_text(), text);
  }
}

#[test]
fn private_and_nonprose_text_neither_teaches_nor_requests_words() {
  let mut editor = chat();
  for text in [
    "/model cardinal",
    "!echo cardinal",
    "see @cardinal",
    "open src/cardinal",
    "use `cardinal`",
    "password: cardinal",
    "cardinal_123",
    "cardinal\u{1b}[m",
  ] {
    editor.add_to_history(text);
    editor.set_prediction(Some(text.into()));
    assert_eq!(editor.ghost_hint(), None, "{text}");
  }
  editor.set_text("car");
  assert_eq!(editor.ghost_hint(), None);
  editor.add_to_history("cardinal");
  assert_eq!(editor.ghost_hint().as_deref(), Some("dinal"));
  for text in [
    "/compact car",
    "!echo car",
    "@car",
    "src/car",
    "let x = car",
  ] {
    editor.set_text(text);
    assert_eq!(editor.ghost_hint(), None, "{text}");
  }
}

#[test]
fn opt_in_replays_only_retained_history_and_resets_clear_suggestions() {
  let mut editor = Editor::new();
  editor.add_to_history("retained");
  editor.set_text("ret");
  assert_eq!(editor.ghost_hint(), None);
  editor.enable_predictions();
  assert_eq!(editor.ghost_hint().as_deref(), Some("ained"));
  for index in 0..MAX_HISTORY {
    editor.add_to_history(if index % 2 == 0 { "first" } else { "second" });
  }
  assert_eq!(editor.ghost_hint(), None);
  editor.set_text("fir");
  editor.set_prediction(Some("first step".into()));
  editor.clear_history();
  assert_eq!(editor.ghost_hint(), None);
  editor.set_prediction(Some("first step".into()));
  editor.set_text("");
  assert_eq!(editor.ghost_hint(), None);
}
