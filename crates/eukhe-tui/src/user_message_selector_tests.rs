use super::*;

fn kb() -> KeybindingsManager {
  KeybindingsManager::new()
}

fn theme() -> Theme {
  Theme::builtin("forge", crate::theme::ColorMode::TrueColor)
}

fn messages() -> Vec<UserMessageItem> {
  (0..12)
    .map(|index| UserMessageItem {
      id: format!("entry-{index}"),
      text: format!("message {index}"),
    })
    .collect()
}

fn row_text(line: &Line) -> String {
  line.iter().map(|span| span.content.as_str()).collect()
}

#[test]
fn escape_cancels_and_enter_selects() {
  let mut selector = UserMessageSelector::new(messages());
  assert_eq!(
    selector.handle_key(&kb(), "escape"),
    UserMessageSelectorAction::Cancel
  );
  // The latest message is preselected; Enter forks from it.
  assert_eq!(
    selector.handle_key(&kb(), "enter"),
    UserMessageSelectorAction::Select("entry-11".to_string())
  );
}

#[test]
fn navigation_wraps_around_the_list() {
  let mut selector = UserMessageSelector::new(messages());
  for _ in 0..12 {
    selector.handle_key(&kb(), "up");
  }
  assert_eq!(
    selector.handle_key(&kb(), "enter"),
    UserMessageSelectorAction::Select("entry-11".to_string())
  );
  selector.handle_key(&kb(), "down");
  assert_eq!(
    selector.handle_key(&kb(), "enter"),
    UserMessageSelectorAction::Select("entry-0".to_string())
  );
}

/// The selector renders through the shared menu grammar: the `>`
/// marker on the selected row, the `(n/m)` scroll row once the window
/// cannot hold every message, the hint row -- and no per-row metadata
/// lines.
#[test]
fn the_pane_renders_through_the_shared_menu_grammar() {
  let selector = UserMessageSelector::new(messages());
  let lines = selector.render(&theme(), 80, &kb());
  let rendered: Vec<String> = lines.iter().map(row_text).collect();
  assert!(
    rendered.iter().any(|row| row.starts_with("> message 11")),
    "the preselected latest message carries the menu marker:\n{rendered:?}"
  );
  assert!(
    rendered.iter().any(|row| row.contains("(12/12)")),
    "the shared scroll row replaces the per-row metadata:\n{rendered:?}"
  );
  assert!(!rendered.iter().any(|row| row.contains("Message 1 of")));
  assert!(rendered
    .iter()
    .any(|row| row.contains("up/down navigate - Enter select - Esc close")));
}

/// The hint never advertises an unbound action: with the cancel
/// binding disabled (an empty user binding), the rendered hint drops
/// the close segment instead of showing an `Esc close` key the
/// selector does not handle.
#[test]
fn the_hint_omits_unbound_actions() {
  let mut bindings = crate::keybindings::KeybindingsConfig::new();
  bindings.insert("tui.select.cancel".to_string(), Vec::new());
  let kb = KeybindingsManager::with_user_bindings(&bindings);
  let selector = UserMessageSelector::new(messages());
  let lines = selector.render(&theme(), 80, &kb);
  let rendered: Vec<String> = lines.iter().map(row_text).collect();
  let hint = rendered
    .iter()
    .find(|row| row.contains("navigate"))
    .expect("the hint row renders");
  assert!(
    hint.contains("Enter select"),
    "the bound action stays: {hint}"
  );
  assert!(!hint.contains("close"), "the unbound action drops: {hint}");
}

#[test]
fn an_empty_session_renders_the_shared_no_match_row() {
  let selector = UserMessageSelector::new(Vec::new());
  let lines = selector.render(&theme(), 80, &kb());
  let rendered: Vec<String> = lines.iter().map(row_text).collect();
  assert!(rendered
    .iter()
    .any(|row| row.contains("No user messages found")));
}
