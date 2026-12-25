use super::*;

fn kb() -> KeybindingsManager {
  KeybindingsManager::new()
}

#[test]
fn yes_no_moves_and_selects() {
  let mut panel = ConfirmPanel::yes_no("Import session", "Replace current session?");
  assert_eq!(panel.handle_key(&kb(), "down"), ConfirmAction::None);
  assert_eq!(
    panel.handle_key(&kb(), "enter"),
    ConfirmAction::Select("No".to_string())
  );
  assert_eq!(panel.handle_key(&kb(), "up"), ConfirmAction::None);
  assert_eq!(
    panel.handle_key(&kb(), "enter"),
    ConfirmAction::Select("Yes".to_string())
  );
}

#[test]
fn escape_and_ctrl_c_cancel() {
  let mut panel = ConfirmPanel::yes_no("t", "m");
  assert_eq!(panel.handle_key(&kb(), "escape"), ConfirmAction::Cancel);
  assert_eq!(panel.handle_key(&kb(), "ctrl+c"), ConfirmAction::Cancel);
}

#[test]
fn the_message_lines_render() {
  let theme = crate::theme::Theme::builtin("forge", crate::theme::ColorMode::TrueColor);
  let panel = ConfirmPanel::yes_no(
    "Session cwd not found",
    "cwd from session file does not exist\n/old/path\n\ncontinue in current cwd\n/new/path",
  );
  let rows = panel.render(&theme, 80, &kb());
  let text = rows
    .iter()
    .map(|line| {
      line
        .iter()
        .map(|span| span.content.clone())
        .collect::<String>()
    })
    .collect::<Vec<_>>();
  assert!(text.iter().any(|row| row.contains("Session cwd not found")));
  assert!(text
    .iter()
    .any(|row| row.contains("continue in current cwd")));
  assert!(text.iter().any(|row| row.contains("> Yes")));
  assert!(text.iter().any(|row| row.contains("  No")));
  // The shared hint-row grammar (the pickers' vocabulary shape).
  assert!(text
    .iter()
    .any(|row| row.contains("up/down navigate - Enter select - Esc close")));
}
