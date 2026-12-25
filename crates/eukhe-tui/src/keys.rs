use crossterm::event as ct;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

pub type KeyId = String;

#[must_use]
pub fn key_event_to_id(key: &KeyEvent) -> Option<KeyId> {
  if key.kind == ct::KeyEventKind::Release {
    // Release events are filtered (TS wantsKeyRelease opt-in); repeats behave as presses.
    return None;
  }
  if key
    .modifiers
    .intersects(KeyModifiers::HYPER | KeyModifiers::META)
  {
    return None;
  }
  let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
  let alt = key.modifiers.contains(KeyModifiers::ALT);
  let shift = key.modifiers.contains(KeyModifiers::SHIFT);
  let super_key = key.modifiers.contains(KeyModifiers::SUPER);
  let with_alt_precedence = |other: KeyModifiers| {
    // On Enter and Backspace, Alt alone takes precedence unless Super keeps the chord distinct.
    if alt && !super_key {
      KeyModifiers::ALT
    } else {
      key.modifiers & (other | KeyModifiers::ALT | KeyModifiers::SUPER)
    }
  };
  let (name, modifiers) = match key.code {
    KeyCode::Char(c) => {
      if ctrl {
        return Some(ctrl_char_id(c, alt, shift, super_key));
      }
      if super_key {
        let shift_prefix = if shift || c.is_ascii_uppercase() {
          "shift+"
        } else {
          ""
        };
        let alt_prefix = if alt { "alt+" } else { "" };
        return Some(format!(
          "{alt_prefix}{shift_prefix}super+{}",
          c.to_ascii_lowercase()
        ));
      }
      if c == '\r' || c == '\n' {
        return Some(if alt {
          "alt+enter".into()
        } else if shift {
          "shift+enter".into()
        } else {
          "enter".into()
        });
      }
      if alt {
        if c == ' ' {
          return Some("alt+space".into());
        }
        if !crate::enhanced_keys::kitty_active() {
          match c {
            'p' => return Some("alt+up".into()),
            'n' => return Some("alt+down".into()),
            'b' => return Some("alt+left".into()),
            'f' => return Some("alt+right".into()),
            'B' if shift => return Some("alt+left".into()),
            'F' if shift => return Some("alt+right".into()),
            _ => {}
          }
        }
        let prefix = if shift || c.is_ascii_uppercase() {
          "shift+alt+"
        } else {
          "alt+"
        };
        return Some(format!("{prefix}{}", c.to_ascii_lowercase()));
      }
      if c == '\t' {
        return Some(if shift {
          "shift+tab".into()
        } else {
          "tab".into()
        });
      }
      if c == ' ' {
        if shift {
          return Some("shift+space".into());
        }
        return Some("space".into());
      }
      return Some(c.to_string());
    }
    KeyCode::Enter => ("enter", with_alt_precedence(KeyModifiers::SHIFT)),
    // A decoded Ctrl+Backspace is distinct from a raw 0x08 (plain Backspace).
    KeyCode::Backspace => ("backspace", with_alt_precedence(KeyModifiers::CONTROL)),
    KeyCode::Tab => (
      "tab",
      key.modifiers & (KeyModifiers::SHIFT | KeyModifiers::SUPER),
    ),
    // Unlike Tab, the meta-wrapped ESC ESC [ Z keeps Alt and forces Shift.
    KeyCode::BackTab => (
      "tab",
      (key.modifiers & (KeyModifiers::ALT | KeyModifiers::SUPER)) | KeyModifiers::SHIFT,
    ),
    KeyCode::Esc => ("escape", key.modifiers & KeyModifiers::SUPER),
    KeyCode::F(n) => return Some(modified_name(&format!("f{n}"), key.modifiers)),
    code => (plain_key_name(code)?, key.modifiers),
  };
  Some(modified_name(name, modifiers))
}

/// The id name of a navigation key whose modifiers pass through unchanged.
fn plain_key_name(code: KeyCode) -> Option<&'static str> {
  const PLAIN_KEYS: [(KeyCode, &str); 10] = [
    (KeyCode::Left, "left"),
    (KeyCode::Right, "right"),
    (KeyCode::Up, "up"),
    (KeyCode::Down, "down"),
    (KeyCode::Home, "home"),
    (KeyCode::End, "end"),
    (KeyCode::PageUp, "pageUp"),
    (KeyCode::PageDown, "pageDown"),
    (KeyCode::Delete, "delete"),
    (KeyCode::Insert, "insert"),
  ];
  PLAIN_KEYS
    .iter()
    .find_map(|(bound, name)| (*bound == code).then_some(*name))
}

fn modified_name(name: &str, modifiers: KeyModifiers) -> String {
  let shift = if modifiers.contains(KeyModifiers::SHIFT) {
    "shift+"
  } else {
    ""
  };
  let control = if modifiers.contains(KeyModifiers::CONTROL) {
    "ctrl+"
  } else {
    ""
  };
  let alt = if modifiers.contains(KeyModifiers::ALT) {
    "alt+"
  } else {
    ""
  };
  let super_key = if modifiers.contains(KeyModifiers::SUPER) {
    "super+"
  } else {
    ""
  };
  [shift, control, alt, super_key, name].concat()
}

/// The ctrl-modified character identities (TS parseKey/formatParsedKey):
///
/// - Shift+ctrl/alt+letter: the kitty CSI-u shifted alternate resolves to
///   the produced uppercase char with SHIFT cleared by crossterm's parser,
///   and the no-alternate form keeps the SHIFT bit; both report the TS
///   `shift+ctrl+<letter>` identity (the bound `shift+ctrl+o` tree filter).
/// - Raw LF: crossterm parses it as Ctrl+J because the app runs raw mode.
///   TS maps `\n` to shift+enter while the kitty protocol is active
///   (Ghostty's `shift+enter=text:\n` mapping) and to enter otherwise
///   (a legacy LF is an Enter). A real Ctrl+J under kitty is the same
///   crossterm event as Ghostty's mapping, so it inserts the newline
///   (TS leaves the CSI-u Ctrl+J unbound -- documented divergence).
/// - The xterm 0x1c-0x1f control-byte complement: crossterm folds it into
///   `Char('4'..='7') + CTRL`, but TS keeps the literal ids (`\x1c` is
///   "ctrl+\\", `\x1d` is "ctrl+]", `\x1f` is "ctrl+-"; `ctrl+]` and
///   `ctrl+-` are bound in the editor). The remap stays legacy-only:
///   under the kitty protocol the same Char+CTRL events are the real
///   CSI-u ctrl+digit keys.
fn ctrl_char_id(c: char, alt: bool, shift: bool, super_key: bool) -> String {
  let lower = c.to_ascii_lowercase();
  let shifted = shift || c.is_ascii_uppercase();
  let super_prefix = if super_key { "super+" } else { "" };
  if shifted {
    return if alt {
      format!("shift+ctrl+alt+{super_prefix}{lower}")
    } else {
      format!("shift+ctrl+{super_prefix}{lower}")
    };
  }
  if !alt && lower == 'j' {
    return if super_key {
      if crate::enhanced_keys::kitty_active() {
        "shift+super+enter".to_string()
      } else {
        "super+enter".to_string()
      }
    } else if crate::enhanced_keys::kitty_active() {
      "shift+enter".to_string()
    } else {
      "enter".to_string()
    };
  }
  if alt {
    return format!("ctrl+alt+{super_prefix}{lower}");
  }
  if !crate::enhanced_keys::kitty_active() {
    match lower {
      '4' => return "ctrl+\\".to_string(),
      '5' => return "ctrl+]".to_string(),
      '7' => return "ctrl+-".to_string(),
      _ => {}
    }
  }
  format!("ctrl+{super_prefix}{lower}")
}

#[cfg(test)]
#[path = "keys_tests.rs"]
mod tests;
