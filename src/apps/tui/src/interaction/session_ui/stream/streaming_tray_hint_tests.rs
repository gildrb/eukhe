use super::streaming_tray_hint;
use crate::input::keybindings::{KeybindingsConfig, KeybindingsManager};

/// TS `!this.isAgentStreaming() || !text.trim()` -- an idle session or
/// an empty (whitespace-only) draft shows no hint.
#[test]
fn idle_or_empty_draft_shows_no_hint() {
  let kb = KeybindingsManager::new();
  assert_eq!(streaming_tray_hint(&kb, false, "draft"), None);
  assert_eq!(streaming_tray_hint(&kb, true, ""), None);
  assert_eq!(streaming_tray_hint(&kb, true, "   "), None);
}

/// A user-rebound follow-up key spells through the effective binding
/// (TS `keyText("app.message.followUp")`).
#[test]
fn the_hint_spells_a_rebound_follow_up_key() {
  let mut config = KeybindingsConfig::new();
  config.insert(
    "app.message.followUp".to_string(),
    vec!["ctrl+q".to_string()],
  );
  let kb = KeybindingsManager::with_user_bindings(&config);
  assert!(streaming_tray_hint(&kb, true, "draft").is_some_and(|hint| hint.contains("Ctrl+Q")));
}
