use super::already_running_warning;
use crate::input::keybindings::KeybindingsManager;

#[test]
fn the_running_guard_names_the_clear_key() {
  let warning = already_running_warning(&KeybindingsManager::new());
  assert!(
    warning.starts_with(&format!(
      "{} A bash command is already running. Press ",
      crate::render::glyphs::WARN
    )) && warning.ends_with(" to cancel it first."),
    "the guard sentence matches TS: {warning}"
  );
  assert!(warning.contains("Ctrl+C"));
}
