use super::*;
use crate::input::editor::EditorEvent;

fn chat() -> Editor {
  Editor::prompt()
}

#[test]
fn fresh_prompt_completes_in_context_without_submitting_or_stealing_motion() {
  let mut editor = chat();
  for key in ["h", "e", "l"] {
    editor.handle_input(key);
  }
  assert_eq!(editor.ghost_hint().as_deref(), Some("lo"));
  editor.handle_input("left");
  assert_eq!(editor.ghost_hint(), None);
  editor.handle_input("right");
  assert_eq!(editor.get_text(), "hel");
  editor.handle_input("right");
  assert_eq!(editor.get_text(), "hello");
  editor.handle_input("ctrl+-");
  assert_eq!(editor.get_text(), "hel");
  editor.handle_input("escape");
  assert_eq!(editor.ghost_hint(), None);
  editor.handle_input("enter");
  assert!(matches!(
    editor.take_events().last(),
    Some(EditorEvent::Submitted(text)) if text == "hel"
  ));
  editor.handle_paste("Can you hel");
  assert_eq!(editor.ghost_hint().as_deref(), Some("p"));
  editor.handle_input("tab");
  assert_eq!(editor.get_text(), "Can you help");
  assert!(!editor.has_pending_autocomplete());
}

#[test]
fn next_word_tracks_real_keys_in_the_composed_prompt() {
  use crate::input::keys::key_event_to_id;
  use crate::preferences::theme::{ColorMode, Theme};
  use crate::render::view::AgentView;
  use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

  let mut view = AgentView::new(Theme::builtin("forge", ColorMode::TrueColor));
  let press = |view: &mut AgentView, code| {
    let event = KeyEvent::new(code, KeyModifiers::NONE);
    let id = key_event_to_id(&event).expect("prompt key");
    view.editor.handle_input(&id);
    view.editor.materialize_autocomplete();
  };
  for ch in "run the".chars() {
    press(&mut view, KeyCode::Char(ch));
  }
  for (key, draft, visible) in [
    (KeyCode::Char(' '), "run the ", "> run the tests"),
    (KeyCode::Char('t'), "run the t", "> run the tests"),
    (KeyCode::Esc, "run the t", "> run the t"),
    (KeyCode::Right, "run the t", "> run the t"),
    (KeyCode::Char('e'), "run the te", "> run the tests"),
    (KeyCode::Tab, "run the tests", "> run the tests"),
  ] {
    press(&mut view, key);
    let frame = view.compose(80, 24);
    let cursor = frame.cursor.expect("prompt cursor");
    let row: String = frame.live[cursor.row]
      .iter()
      .map(|s| s.content.as_str())
      .collect();
    assert_eq!(row.trim_end(), visible, "{key:?}");
    assert_eq!(view.editor.get_text(), draft, "{key:?}");
  }
}

#[test]
fn history_continues_the_most_specific_phrase_without_replacing_the_lead() {
  let mut editor = chat();
  editor.restore_prompt_history(
    [
      "Please review the token: cardinal",
      "Please review the changes\nthen continue",
      "Find the latest issue",
      "Please review the café changes, please!",
      "Please review the older branch",
    ]
    .into_iter(),
  );
  for ch in "now review the ".chars() {
    editor.handle_input(&ch.to_string());
  }
  assert_eq!(
    editor.ghost_hint().as_deref(),
    Some("café changes, please!")
  );
  editor.handle_input("c");
  assert_eq!(editor.ghost_hint().as_deref(), Some("afé changes, please!"));
  editor.take_events();
  editor.handle_input("right");
  assert!(
    matches!(editor.take_events().as_slice(), [EditorEvent::Changed(text)] if text == "now review the café changes, please!")
  );
  editor.handle_input("ctrl+-");
  assert_eq!(editor.get_text(), "now review the c");
  editor.handle_input("escape");
  assert_eq!(editor.ghost_hint(), None);
  for weak in ["the ", "unrelated the ", "unrelated the c", "review\nthe "] {
    editor.set_text(weak);
    assert_eq!(editor.ghost_hint(), None, "{weak}");
  }
}

#[test]
fn matching_prompt_continues_across_spaces_and_accepts_the_latest_tail_as_one_edit() {
  let mut editor = chat();
  editor.add_to_history("Review the old branch");
  editor.add_to_history("Review the café changes, please!");
  editor.add_to_history("Review the password: cardinal");
  editor.add_to_history("Review the !echo command");
  editor.add_to_history("Review the plan\nthen continue");
  editor.add_to_history("Review the /model command");
  editor.set_text("review the");
  assert_eq!(
    editor.ghost_hint().as_deref(),
    Some(" café changes, please!")
  );
  editor.handle_input("space");
  assert_eq!(
    editor.ghost_hint().as_deref(),
    Some("café changes, please!")
  );
  editor.handle_input("tab");
  assert_eq!(editor.get_text(), "review the café changes, please!");
  editor.handle_input("ctrl+-");
  assert_eq!(editor.get_text(), "review the ");
  editor.handle_input("escape");
  editor.handle_input("o");
  assert_eq!(editor.ghost_hint().as_deref(), Some("ld branch"));
}

#[test]
fn restored_history_never_replays_commands_or_carries_a_previous_session() {
  let mut editor = chat();
  editor.add_to_history("cardinal directions");
  editor.set_text("card");
  editor.handle_input("tab");
  editor.set_prediction(Some("Continue".into()));
  editor.reset_prompt();
  editor.restore_prompt_history(
    [
      "!echo unsafe",
      "password: cardinal",
      "判断部署结果",
      "/model",
    ]
    .into_iter(),
  );
  editor.handle_input("ctrl+-");
  assert!(editor.is_empty());
  assert_eq!(editor.ghost_hint(), None);
  editor.handle_input("up");
  assert_eq!(editor.get_text(), "判断部署结果");
  editor.handle_input("up");
  assert_eq!(editor.get_text(), "判断部署结果");
  editor.set_text("card");
  assert_eq!(editor.ghost_hint(), None);
  editor.set_text("判断");
  assert_eq!(editor.ghost_hint().as_deref(), Some("部署结果"));
}

#[test]
fn matching_case_uses_the_original_unicode_offsets_for_the_tail() {
  let mut editor = chat();
  editor.add_to_history("\u{212a}eep the café open");
  editor.set_text("keep");
  editor.handle_input("right");
  assert_eq!(editor.get_text(), "keep the café open");
}

#[test]
fn prediction_never_starts_in_the_middle_of_a_grapheme() {
  let mut editor = chat();
  editor.add_to_history("cafe\u{301} noir");
  editor.set_text("cafe");
  assert_eq!(editor.ghost_hint(), None);
  editor.handle_input("\u{301}");
  assert_eq!(editor.ghost_hint().as_deref(), Some(" noir"));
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
  editor.set_text("retai");
  assert_eq!(editor.ghost_hint(), None);
  editor.enable_predictions();
  assert_eq!(editor.ghost_hint().as_deref(), Some("ned"));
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
