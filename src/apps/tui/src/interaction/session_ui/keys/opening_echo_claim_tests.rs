use super::opening_echo_key_claimed;
use crate::input::editor::Editor;
use crate::input::keybindings::{KeybindingsConfig, KeybindingsManager};
use std::collections::BTreeMap;

fn manager(bindings: &[(&str, &str)]) -> KeybindingsManager {
  let config: KeybindingsConfig = bindings
    .iter()
    .map(|(action, key)| (action.to_string(), vec![key.to_string()]))
    .collect::<BTreeMap<_, _>>();
  KeybindingsManager::with_user_bindings(&config)
}

fn editor_with(text: &str) -> Editor {
  let mut editor = Editor::new();
  if !text.is_empty() {
    editor.set_text(text);
  }
  editor
}

#[test]
fn default_left_on_the_empty_editor_is_claimed() {
  let kb = KeybindingsManager::new();
  let editor = editor_with("");
  assert!(
    opening_echo_key_claimed(&kb, "left", &editor),
    "left on the empty editor is app.agents.back, not an editor motion"
  );
}

#[test]
fn default_left_with_text_is_not_claimed() {
  let kb = KeybindingsManager::new();
  let editor = editor_with("draft");
  assert!(
    !opening_echo_key_claimed(&kb, "left", &editor),
    "left with text is the editor's cursor motion"
  );
}

#[test]
fn plain_editor_keys_stay_unclaimed_by_default() {
  let kb = KeybindingsManager::new();
  for (id, text) in [
    ("space", ""),
    ("backspace", ""),
    ("delete", ""),
    ("right", ""),
    ("a", ""),
    ("z", "draft"),
  ] {
    let editor = editor_with(text);
    assert!(
      !opening_echo_key_claimed(&kb, id, &editor),
      "{id} must stay the editor fallback under default bindings"
    );
  }
}

#[test]
fn opening_echo_handles_a_visible_prediction_before_the_session_is_ready() {
  let mut editor = Editor::prompt();
  editor.add_to_history("please");
  editor.set_text("ple");
  assert!(!opening_echo_key_claimed(
    editor.keybindings(),
    "escape",
    &editor
  ));
  editor.handle_input("escape");
  editor.restore_prompt_history(std::iter::empty());
  assert_eq!(editor.ghost_hint(), None);
  assert!(opening_echo_key_claimed(
    editor.keybindings(),
    "escape",
    &editor
  ));
}

#[test]
fn a_user_bound_single_char_action_is_claimed() {
  let kb = manager(&[("app.session.new", "a")]);
  let editor = editor_with("");
  assert!(
    opening_echo_key_claimed(&kb, "a", &editor),
    "a user-bound 'a' must run its action, not type an 'a'"
  );
}

#[test]
fn a_user_bound_space_action_is_claimed() {
  let kb = manager(&[("app.session.new", "space")]);
  let editor = editor_with("");
  assert!(
    opening_echo_key_claimed(&kb, "space", &editor),
    "a user-bound space must run its action"
  );
  let unbound = manager(&[("app.session.new", "f9")]);
  assert!(!opening_echo_key_claimed(&unbound, "space", &editor));
}

#[test]
fn a_rebound_agents_back_frees_left_for_the_editor() {
  let kb = manager(&[("app.agents.back", "alt+left")]);
  let editor = editor_with("");
  assert!(
    !opening_echo_key_claimed(&kb, "left", &editor),
    "with agents.back rebound, left is the editor's cursor motion"
  );
}

#[test]
fn the_always_fire_arms_are_claimed() {
  let kb = KeybindingsManager::new();
  let editor = editor_with("draft");
  for id in [
    "escape",
    "ctrl+c",
    "ctrl+z",
    "ctrl+l",
    "alt+m",
    "ctrl+p",
    "shift+tab",
    "shift+alt+tab",
    "ctrl+o",
    "alt+a",
    "ctrl+g",
    "ctrl+s",
    "alt+up",
    "alt+down",
    "alt+enter",
  ] {
    assert!(
      opening_echo_key_claimed(&kb, id, &editor),
      "{id} is an always-fire app arm and must be claimed"
    );
  }
}

#[test]
fn the_empty_editor_session_arms_claim_only_when_empty() {
  let kb = manager(&[("app.session.tree", "ctrl+t")]);
  assert!(opening_echo_key_claimed(&kb, "ctrl+t", &editor_with("")));
  assert!(!opening_echo_key_claimed(
    &kb,
    "ctrl+t",
    &editor_with("draft")
  ));
}

#[test]
fn cvar_and_broken_binds_are_claimed() {
  let dir = tempfile::tempdir().unwrap();
  std::fs::write(
    dir.path().join("binds.cfg"),
    "bind g \"toggle compaction.enabled\"\nbind h \"missing\"\n",
  )
  .unwrap();
  let kb = KeybindingsManager::create(dir.path());
  let editor = editor_with("draft");
  assert!(opening_echo_key_claimed(&kb, "g", &editor));
  assert!(opening_echo_key_claimed(&kb, "h", &editor));
  assert!(!opening_echo_key_claimed(&kb, "j", &editor));
}
