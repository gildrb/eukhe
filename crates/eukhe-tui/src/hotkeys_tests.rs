use super::*;
use crate::keybindings::HOST_ALT_LABEL;

#[test]
fn guide_renders_default_keys() {
  let kb = KeybindingsManager::new();
  let guide = hotkeys_guide(&kb);
  assert!(guide.contains("| `Ctrl+O` | Cycle overview"), "{guide}");
  assert!(
    guide.contains("| `Esc` | Clear input / cancel autocomplete |"),
    "{guide}"
  );
  // The interrupt row is conditional: no default binding, no row.
  assert!(!guide.contains("Interrupt current operation |"), "{guide}");
  // The `?` quick-shortcut overlay is removed (the operator's
  // 2026-09-26 directive): the guide keeps no reference to it.
  assert!(!guide.contains("quick shortcuts"), "{guide}");
  assert!(
    guide.contains("| `Ctrl+Z` | Suspend to background |"),
    "{guide}"
  );
  assert!(
    guide.contains("| `Shift+Ctrl+up` / `Shift+Ctrl+down` | Select one paragraph |"),
    "{guide}"
  );
  assert!(guide.contains("Select to start / end of text"), "{guide}");
  assert!(
    guide.contains(&format!(
      "| `{HOST_ALT_LABEL}+up` / `{HOST_ALT_LABEL}+down` | Browse and edit queued messages |"
    )),
    "{guide}"
  );
  assert!(
    guide.contains(&format!(
      "| `Shift+Tab` / `Shift+{HOST_ALT_LABEL}+Tab` | Next / previous thinking level |"
    )),
    "{guide}"
  );
  // The fullscreen transcript window's keys.
  assert!(
    guide.contains("| `PageUp` / `PageDown` | Scroll transcript by page |"),
    "{guide}"
  );
  assert!(guide.contains("| `Ctrl+Home` | Scroll to top |"), "{guide}");
  assert!(
    guide.contains("| `Ctrl+End` | Scroll to bottom and follow output |"),
    "{guide}"
  );
}

#[test]
fn guide_renders_user_overrides() {
  let mut cfg = crate::keybindings::KeybindingsConfig::new();
  cfg.insert(
    "app.tools.expand".to_string(),
    vec!["ctrl+alt+x".to_string()],
  );
  let kb = KeybindingsManager::with_user_bindings(&cfg);
  let guide = hotkeys_guide(&kb);
  assert!(
    guide.contains(&format!("| `Ctrl+{HOST_ALT_LABEL}+X` | Cycle overview")),
    "{guide}"
  );
  assert!(!guide.contains("`Ctrl+O`"), "{guide}");
}

#[test]
fn guide_renders_disabled_binding_with_empty_key_cell() {
  let mut cfg = crate::keybindings::KeybindingsConfig::new();
  cfg.insert("app.tools.expand".to_string(), Vec::new());
  let kb = KeybindingsManager::with_user_bindings(&cfg);
  let guide = hotkeys_guide(&kb);
  assert!(guide.contains("| `` | Cycle overview"), "{guide}");
  // Key by key: macOS's `Ctrl+Option+]` holds `Ctrl+O` as a
  // substring, but no key cell holds the Ctrl+O key.
  assert!(
    guide
      .split(|c: char| c == '`' || c == '/' || c.is_whitespace())
      .all(|key| key != "Ctrl+O"),
    "{guide}"
  );
}
