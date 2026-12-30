use super::*;

fn kb() -> KeybindingsManager {
  KeybindingsManager::new()
}

fn theme() -> Theme {
  Theme::builtin("forge", crate::preferences::theme::ColorMode::TrueColor)
}

fn rows() -> Vec<SelectorRow> {
  vec![
    SelectorRow::Group("Resources".to_string()),
    SelectorRow::Item {
      key: "kernel".to_string(),
      label: "Kernel".to_string(),
      checked: true,
      type_label: "tool".to_string(),
      path: "eukhe-core/kernel".to_string(),
    },
    SelectorRow::Item {
      key: "browser".to_string(),
      label: "Browser".to_string(),
      checked: false,
      type_label: "tool".to_string(),
      path: "eukhe-core/browser".to_string(),
    },
  ]
}

#[test]
fn escape_closes_and_space_toggles() {
  let mut selector = ConfigSelector::new(rows());
  assert_eq!(
    selector.handle_key("escape", &kb()),
    Some(SelectorAction::Close)
  );
  let mut selector = ConfigSelector::new(rows());
  assert_eq!(
    selector.handle_key("space", &kb()),
    Some(SelectorAction::Toggle {
      key: "kernel".to_string(),
      enabled: false
    })
  );
  assert_eq!(selector.checked("kernel"), Some(false));
}

/// TS `ConfigSelectorComponent.handleInput`'s final arm hands every
/// non-intercepted key to the search `Input`, so the word and line
/// kills (ctrl+w, ctrl+u) edit the filter.
#[test]
fn word_and_line_edits_reach_the_filter() {
  let mut selector = ConfigSelector::new(rows());
  for key in ["k", "e", "r", "n", "e", "l"] {
    selector.handle_key(key, &kb());
  }
  assert_eq!(selector.query(), "kernel");
  selector.handle_key("ctrl+w", &kb());
  assert_eq!(selector.query(), "", "ctrl+w deletes the typed word");
  for key in ["b", "r", "o", "w", "s", "e", "r"] {
    selector.handle_key(key, &kb());
  }
  assert_eq!(selector.query(), "browser");
  selector.handle_key("ctrl+u", &kb());
  assert_eq!(selector.query(), "", "ctrl+u clears the line");
}

/// The filter's full grammar: home+delete edits the head, undo takes
/// an edit back (TS the search `Input`'s bindings on the whole key
/// ids).
#[test]
fn cursor_and_undo_bindings_reach_the_filter() {
  let mut selector = ConfigSelector::new(rows());
  for key in ["a", "b", "c"] {
    selector.handle_key(key, &kb());
  }
  assert_eq!(selector.query(), "abc");
  selector.handle_key("home", &kb());
  selector.handle_key("delete", &kb());
  assert_eq!(selector.query(), "bc", "home+delete removes the head");
  selector.handle_key("ctrl+-", &kb());
  assert_eq!(selector.query(), "abc", "undo takes the delete back");
}

/// The no-match edge state recovers through the same grammar: a
/// garbage query that empties the list backspaces away, and the rows
/// return.
#[test]
fn the_no_match_state_recovers_through_backspace() {
  let mut selector = ConfigSelector::new(rows());
  for key in ["z", "z"] {
    selector.handle_key(key, &kb());
  }
  assert!(selector.filtered.is_empty(), "garbage matches no row");
  selector.handle_key("backspace", &kb());
  selector.handle_key("backspace", &kb());
  assert_eq!(selector.query(), "");
  assert_eq!(selector.filtered.len(), rows().len(), "every row returns");
}

/// The frame renders through the shared menu grammar: the title, the
/// search field, the marker row, and the hint status row (the hints
/// ride the bottom row, not a header line).
#[test]
fn the_frame_renders_through_the_shared_menu_grammar() {
  let selector = ConfigSelector::new(rows());
  let lines = selector.render(&theme(), 80, &kb());
  let rendered: Vec<String> = lines
    .iter()
    .map(|line| line.iter().map(|span| span.content.as_str()).collect())
    .collect();
  assert!(rendered
    .iter()
    .any(|row| row.contains("Resource Configuration")));
  assert!(rendered.iter().any(|row| row.contains("[x] Kernel")));
  assert!(rendered.iter().any(|row| row.contains(&format!(
    "Space toggle{}Esc close",
    crate::render::glyphs::SEP
  ))));
}
