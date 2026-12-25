use super::*;

fn kb() -> KeybindingsManager {
  KeybindingsManager::new()
}

fn messages() -> Vec<UserMessageItem> {
  (0..12)
    .map(|index| UserMessageItem {
      id: format!("entry-{index}"),
      text: format!("message {index}"),
    })
    .collect()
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
