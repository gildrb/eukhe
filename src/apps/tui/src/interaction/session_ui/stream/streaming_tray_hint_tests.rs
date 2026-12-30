use super::streaming_tray_hint;
use crate::input::keybindings::{KeybindingsConfig, KeybindingsManager, HOST_ALT_LABEL};

/// TS `getTrayOverrideLabel`'s streaming arm: the follow-up hint names
/// the effective `app.message.followUp` key (the default is
/// alt+enter).
#[test]
fn the_hint_names_the_follow_up_key_over_a_draft() {
  let kb = KeybindingsManager::new();
  assert_eq!(
    streaming_tray_hint(&kb, true, "a draft in the editor"),
    Some(format!("{HOST_ALT_LABEL}+Enter to queue message")),
    "the default binding renders the TS sentence"
  );
}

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
  assert_eq!(
    streaming_tray_hint(&kb, true, "draft"),
    Some("Ctrl+Q to queue message".to_string()),
    "the hint follows the effective binding"
  );
}
