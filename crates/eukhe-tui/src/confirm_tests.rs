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
