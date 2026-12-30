use super::*;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// Shift-modified printables must reach the editor as their produced
/// character. The kitty protocol's `report alternate keys` flag makes
/// the terminal carry the shifted character (`shift+=` arrives as
/// `CSI 61:43;2u`), and crossterm's CSI-u parser resolves it to
/// `Char('+')` with SHIFT cleared before this layer sees the event.
#[test]
fn shifted_printables_map_to_the_produced_character() {
  let range = [
    ('!', "49:33"),
    ('?', "47:63"),
    ('"', "39:34"),
    ('+', "61:43"),
    (':', "59:58"),
  ];
  for (produced, sequence) in range {
    let event = KeyEvent::new(KeyCode::Char(produced), KeyModifiers::NONE);
    let id = key_event_to_id(&event);
    assert_eq!(
      id.as_deref(),
      Some(produced.to_string().as_str()),
      "shifted range item `{sequence}`"
    );
  }
}

/// A kitty CSI-u event WITHOUT the shifted alternate (`CSI 61;2u` --
/// no `report alternate keys`) arrives as the base key plus SHIFT;
/// the id keeps the base character (TS `decodeKittyPrintable` falls
/// back to the reported codepoint the same way).
#[test]
fn shift_modified_base_key_keeps_the_base_character() {
  let event = KeyEvent::new(KeyCode::Char('='), KeyModifiers::SHIFT);
  assert_eq!(key_event_to_id(&event).as_deref(), Some("="));
}

/// The shifted range inserts through the editor: each event decodes to
/// the produced character and lands in the buffer (the dogfood class --
/// a shifted key that produced NOTHING -- regresses here).
#[test]
fn editor_inserts_the_full_shifted_range() {
  let mut editor = crate::input::editor::Editor::new();
  for (produced, _) in [
    ('+', "61:43"),
    ('!', "49:33"),
    ('?', "47:63"),
    ('"', "39:34"),
    (':', "59:58"),
  ] {
    let event = KeyEvent::new(KeyCode::Char(produced), KeyModifiers::NONE);
    let Some(id) = key_event_to_id(&event) else {
      panic!("shifted key {produced:?} dropped at the id layer");
    };
    editor.handle_input(&id);
  }
  assert_eq!(editor.get_text(), "+!?\":");
}

/// The kitty event-type matrix (keys.ts:505): a repeat behaves as a
/// press, a release is dropped -- `CSI 97;1:2u` and `CSI 97;1:3u` are
/// the crossterm kinds Repeat/Release.
#[test]
fn kitty_repeats_press_and_releases_are_dropped() {
  let press = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE);
  let repeat = KeyEvent::new_with_kind(
    KeyCode::Char('a'),
    KeyModifiers::NONE,
    ct::KeyEventKind::Repeat,
  );
  let release = KeyEvent::new_with_kind(
    KeyCode::Char('a'),
    KeyModifiers::NONE,
    ct::KeyEventKind::Release,
  );
  assert_eq!(key_event_to_id(&press).as_deref(), Some("a"));
  assert_eq!(key_event_to_id(&repeat).as_deref(), Some("a"));
  assert_eq!(key_event_to_id(&release), None);
  // The dedicated key classes too (arrows and function keys carry
  // the event type the same way: `CSI 1;1:3A`, `CSI 3;1:3~`).
  let up_release =
    KeyEvent::new_with_kind(KeyCode::Up, KeyModifiers::NONE, ct::KeyEventKind::Release);
  let delete_release = KeyEvent::new_with_kind(
    KeyCode::Delete,
    KeyModifiers::NONE,
    ct::KeyEventKind::Release,
  );
  assert_eq!(key_event_to_id(&up_release), None);
  assert_eq!(key_event_to_id(&delete_release), None);
}

/// The shift+ctrl/alt+letter kitty identities (keys.ts:788): the CSI-u
/// alternate resolves to the produced uppercase char with SHIFT
/// cleared (`shift+ctrl+o` arrives as Char('O')+CTRL), and the
/// no-alternate form keeps the SHIFT bit (`CSI 111;5u` is
/// Char('o')+CTRL+SHIFT). Both report `shift+ctrl+o` -- the bound
/// tree-filter id -- and never fold into the wrong `ctrl+o`.
#[test]
fn shift_ctrl_and_alt_letters_report_the_shifted_identity() {
  // `CSI 111:79;5u` (alternate form): SHIFT consumed by crossterm.
  let alternate = KeyEvent::new(KeyCode::Char('O'), KeyModifiers::CONTROL);
  assert_eq!(key_event_to_id(&alternate).as_deref(), Some("shift+ctrl+o"));
  // `CSI 111;5u` (no alternate): SHIFT bit still present.
  let plain = KeyEvent::new(
    KeyCode::Char('o'),
    KeyModifiers::CONTROL | KeyModifiers::SHIFT,
  );
  assert_eq!(key_event_to_id(&plain).as_deref(), Some("shift+ctrl+o"));
  // Alt combos take the same shift-first identity (formatParsedKey).
  let alt_shift = KeyEvent::new(KeyCode::Char('o'), KeyModifiers::ALT | KeyModifiers::SHIFT);
  assert_eq!(key_event_to_id(&alt_shift).as_deref(), Some("shift+alt+o"));
  // A plain ctrl+letter keeps its id.
  let ctrl_o = KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL);
  assert_eq!(key_event_to_id(&ctrl_o).as_deref(), Some("ctrl+o"));
  // Legacy ESC+uppercase carries the SHIFT bit: `\x1bA` is
  // shift+alt+a, TS parity (never plain "alt+a").
  let esc_a = KeyEvent::new(KeyCode::Char('A'), KeyModifiers::ALT | KeyModifiers::SHIFT);
  assert_eq!(key_event_to_id(&esc_a).as_deref(), Some("shift+alt+a"));
}

/// The bound editor keys that live on xterm's 0x1c-0x1f control-byte
/// complement (keys.ts parseKey: `\x1d` -> "ctrl+]", `\x1f` ->
/// "ctrl+-"): crossterm folds the bytes into Char('4'..='7')+CTRL,
/// so the legacy ids are restored when the kitty protocol is not
/// active; under kitty the same events are the real ctrl+digit keys.
#[test]
fn legacy_control_byte_complement_keeps_the_literal_ids() {
  // The kitty flag is process-global: serialize through the
  // enhanced-keys module's state lock pattern.
  let _guard = crate::terminal::enhanced_keys::TEST_STATE_LOCK
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  crate::terminal::enhanced_keys::set_kitty_active_for_tests(false);
  let ctrl_bracket = KeyEvent::new(KeyCode::Char('5'), KeyModifiers::CONTROL);
  assert_eq!(key_event_to_id(&ctrl_bracket).as_deref(), Some("ctrl+]"));
  let ctrl_underscore = KeyEvent::new(KeyCode::Char('7'), KeyModifiers::CONTROL);
  assert_eq!(key_event_to_id(&ctrl_underscore).as_deref(), Some("ctrl+-"));
  let ctrl_backslash = KeyEvent::new(KeyCode::Char('4'), KeyModifiers::CONTROL);
  assert_eq!(key_event_to_id(&ctrl_backslash).as_deref(), Some("ctrl+\\"));
  // Under the kitty protocol the same event is the real ctrl+digit
  // (`CSI 53;5u`), which TS leaves on the digit id.
  crate::terminal::enhanced_keys::set_kitty_active_for_tests(true);
  assert_eq!(key_event_to_id(&ctrl_bracket).as_deref(), Some("ctrl+5"));
  crate::terminal::enhanced_keys::set_kitty_active_for_tests(false);
}

/// The LF mapping is kitty-mode-aware (keys.ts parseKey): raw LF is
/// crossterm's Ctrl+J because the app runs raw mode. TS maps it to
/// shift+enter under kitty (Ghostty's `shift+enter=text:\n`) and to
/// enter in legacy mode (a legacy LF is an Enter).
#[test]
fn raw_lf_maps_by_kitty_mode() {
  let _guard = crate::terminal::enhanced_keys::TEST_STATE_LOCK
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  let ctrl_j = KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL);
  crate::terminal::enhanced_keys::set_kitty_active_for_tests(true);
  assert_eq!(key_event_to_id(&ctrl_j).as_deref(), Some("shift+enter"));
  crate::terminal::enhanced_keys::set_kitty_active_for_tests(false);
  assert_eq!(key_event_to_id(&ctrl_j).as_deref(), Some("enter"));
  // ctrl+alt+j keeps its own id (the legacy `\x1b\n` form).
  let ctrl_alt_j = KeyEvent::new(
    KeyCode::Char('j'),
    KeyModifiers::CONTROL | KeyModifiers::ALT,
  );
  assert_eq!(key_event_to_id(&ctrl_alt_j).as_deref(), Some("ctrl+alt+j"));
}

/// The shift-modified Enter maps to the `shift+enter` id (the
/// operator's 2026-09-24 directive: Shift+Enter inserts a newline,
/// never submits): a kitty terminal's `CSI 13;2u` parses to
/// Enter+SHIFT, and the editor's `tui.input.newLine` binding
/// consumes the id.
#[test]
fn shift_modified_enter_maps_to_the_newline_id() {
  let shift_enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT);
  assert_eq!(
    key_event_to_id(&shift_enter).as_deref(),
    Some("shift+enter")
  );
  let kb = crate::input::keybindings::KeybindingsManager::new();
  assert!(kb.matches("shift+enter", "tui.input.newLine"));
  assert!(!kb.matches("shift+enter", "tui.input.submit"));
}

/// Super-modified SPECIAL keys keep their super identity (Bugbot
/// round-1 fix): an unbound Cmd combo must match nothing instead of
/// falling through to the bare action -- Cmd+Enter submitting the
/// prompt or Cmd+Backspace deleting a character would be surprising.
#[test]
fn super_modified_special_keys_keep_their_identity() {
  let _guard = crate::terminal::enhanced_keys::TEST_STATE_LOCK
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  crate::terminal::enhanced_keys::set_kitty_active_for_tests(false);
  let cases = [
    (KeyCode::Enter, KeyModifiers::SUPER, "super+enter"),
    (
      KeyCode::Enter,
      KeyModifiers::SUPER | KeyModifiers::SHIFT,
      "shift+super+enter",
    ),
    (KeyCode::Backspace, KeyModifiers::SUPER, "super+backspace"),
    (
      KeyCode::Backspace,
      KeyModifiers::SUPER | KeyModifiers::CONTROL,
      "ctrl+super+backspace",
    ),
    (KeyCode::Tab, KeyModifiers::SUPER, "super+tab"),
    (KeyCode::Esc, KeyModifiers::SUPER, "super+escape"),
    (KeyCode::BackTab, KeyModifiers::SUPER, "shift+super+tab"),
    (
      KeyCode::Char('j'),
      KeyModifiers::CONTROL | KeyModifiers::SUPER,
      "super+enter",
    ),
  ];
  for (code, modifiers, expected) in cases {
    let event = KeyEvent::new(code, modifiers);
    assert_eq!(key_event_to_id(&event).as_deref(), Some(expected));
  }
  // None of them reach the bare actions.
  let kb = crate::input::keybindings::KeybindingsManager::new();
  for id in ["super+enter", "shift+super+enter", "super+backspace"] {
    assert!(
      !kb.matches(id, "tui.input.submit"),
      "{id} must not submit the prompt"
    );
    assert!(
      !kb.matches(id, "tui.editor.deleteCharBackward"),
      "{id} must not delete"
    );
    assert!(
      !kb.matches(id, "app.input.clear"),
      "{id} must not trigger the escape ladder"
    );
  }
}

/// Shift+tab keeps its TS id (`\x1b[Z` -> "shift+tab"; crossterm
/// calls it `BackTab`) even though no keybinding binds it.
#[test]
fn backtab_reports_shift_tab() {
  let backtab = KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE);
  assert_eq!(key_event_to_id(&backtab).as_deref(), Some("shift+tab"));
}

/// rxvt-family alt+arrow encodings (TS `LEGACY_SEQUENCE_KEY_IDS`,
/// keys.ts:460): those terminals send ESC p/n/b/f for
/// Option+Up/Down/Left/Right, and TS parseKey maps the byte sequence
/// BEFORE its alt+letter fallback. crossterm folds the bytes into the
/// same Char+ALT event a real alt+letter press produces, so the
/// mapping is mode-aware (kitty terminals report alt+letter natively).
#[test]
fn rxvt_alt_arrow_folds_map_to_arrows_outside_kitty() {
  let _guard = crate::terminal::enhanced_keys::TEST_STATE_LOCK
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  crate::terminal::enhanced_keys::set_kitty_active_for_tests(false);
  let alt = |c: char, shift: bool| {
    let mut modifiers = KeyModifiers::ALT;
    if shift {
      modifiers |= KeyModifiers::SHIFT;
    }
    KeyEvent::new(KeyCode::Char(c), modifiers)
  };
  assert_eq!(key_event_to_id(&alt('p', false)).as_deref(), Some("alt+up"));
  assert_eq!(
    key_event_to_id(&alt('n', false)).as_deref(),
    Some("alt+down")
  );
  assert_eq!(
    key_event_to_id(&alt('b', false)).as_deref(),
    Some("alt+left")
  );
  assert_eq!(
    key_event_to_id(&alt('f', false)).as_deref(),
    Some("alt+right")
  );
  assert_eq!(
    key_event_to_id(&alt('B', true)).as_deref(),
    Some("alt+left")
  );
  assert_eq!(
    key_event_to_id(&alt('F', true)).as_deref(),
    Some("alt+right")
  );
  // Other uppercase folds keep the TS shift+alt+letter identity (TS
  // matches nothing for them).
  assert_eq!(
    key_event_to_id(&alt('D', true)).as_deref(),
    Some("shift+alt+d")
  );

  crate::terminal::enhanced_keys::set_kitty_active_for_tests(true);
  // Under the kitty protocol the same events are the real combos.
  assert_eq!(key_event_to_id(&alt('p', false)).as_deref(), Some("alt+p"));
  assert_eq!(
    key_event_to_id(&alt('B', true)).as_deref(),
    Some("shift+alt+b")
  );
  crate::terminal::enhanced_keys::set_kitty_active_for_tests(false);
}

/// The merged meta-wrapped `ESC ESC [ Z` (Option+Shift+Tab with
/// option-as-meta) arrives as ALT+BackTab: the id keeps the ALT (TS's
/// double-ESC branch strips alt and matches `\x1b[Z` as shift+tab).
#[test]
fn backtab_keeps_the_alt_identity() {
  let plain = KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE);
  let wrapped = KeyEvent::new(KeyCode::BackTab, KeyModifiers::ALT);
  assert_eq!(key_event_to_id(&plain).as_deref(), Some("shift+tab"));
  assert_eq!(key_event_to_id(&wrapped).as_deref(), Some("shift+alt+tab"));
}

/// The macOS Cmd keys arrive as the SUPER modifier under the kitty
/// protocol (prompt-editor-keybinds): every identity keeps its `super+`
/// prefix so the Cmd bindings (undo/redo, select-all, line and doc
/// jumps, cut/copy) match -- an unbound one still matches nothing.
#[test]
fn super_modified_keys_decode_to_super_ids() {
  let cases = [
    (
      KeyCode::Char('z'),
      KeyModifiers::SUPER,
      "super+z",
      "Cmd+Z undo",
    ),
    (
      KeyCode::Char('Z'),
      KeyModifiers::SUPER,
      "shift+super+z",
      "Cmd+Shift+Z redo family",
    ),
    (
      KeyCode::Left,
      KeyModifiers::SUPER,
      "super+left",
      "Cmd+Left line start",
    ),
    (
      KeyCode::Up,
      KeyModifiers::SUPER,
      "super+up",
      "Cmd+Up doc start",
    ),
    (
      KeyCode::Home,
      KeyModifiers::CONTROL,
      "ctrl+home",
      "Ctrl+Home doc start",
    ),
    (
      KeyCode::Home,
      KeyModifiers::SUPER,
      "super+home",
      "Cmd+Home doc start",
    ),
    (
      KeyCode::End,
      KeyModifiers::SUPER,
      "super+end",
      "Cmd+End doc end",
    ),
    (
      KeyCode::Down,
      KeyModifiers::SUPER | KeyModifiers::SHIFT,
      "shift+super+down",
      "Cmd+Shift+Down select to doc end",
    ),
  ];
  for (code, modifiers, expected, what) in cases {
    let event = KeyEvent::new(code, modifiers);
    assert_eq!(key_event_to_id(&event).as_deref(), Some(expected), "{what}");
  }
  // The new ids resolve against the registry defaults.
  let kb = crate::input::keybindings::KeybindingsManager::new();
  assert!(kb.matches("super+z", "tui.editor.undo"));
  assert!(kb.matches("ctrl+shift+z", "tui.editor.redo"));
  assert!(kb.matches("shift+super+z", "tui.editor.redo"));
  // A ctrl+super combo (Cmd+Ctrl+Shift+Z) is its own identity: it
  // matches nothing (no binding names all three modifiers).
  assert!(!kb.matches("shift+ctrl+super+z", "tui.editor.redo"));
  assert!(kb.matches("super+a", "tui.editor.selectAll"));
  assert!(kb.matches("super+left", "tui.editor.cursorLineStart"));
  assert!(kb.matches("super+right", "tui.editor.cursorLineEnd"));
  assert!(kb.matches("super+up", "tui.editor.cursorDocStart"));
  assert!(kb.matches("super+down", "tui.editor.cursorDocEnd"));
  assert!(kb.matches("super+home", "tui.editor.cursorDocStart"));
  assert!(kb.matches("super+end", "tui.editor.cursorDocEnd"));
  // The list-edge jumps (the agents view handles the ids; home/end
  // stay line motion in the editor scope).
  assert!(kb.matches("home", "tui.select.top"));
  assert!(kb.matches("ctrl+home", "tui.select.top"));
  assert!(kb.matches("end", "tui.select.bottom"));
  assert!(kb.matches("super+down", "tui.select.bottom"));
  assert!(kb.matches("home", "tui.editor.cursorLineStart"));
  assert!(kb.matches("ctrl+up", "tui.editor.cursorParagraphUp"));
  assert!(kb.matches("ctrl+down", "tui.editor.cursorParagraphDown"));
  assert!(kb.matches("shift+super+down", "tui.editor.selectDocEnd"));
  assert!(kb.matches("super+x", "tui.editor.cutSelection"));
  assert!(kb.matches("super+c", "tui.editor.copySelection"));
  // The shift+arrow selection families.
  assert!(kb.matches("shift+left", "tui.editor.selectLeft"));
  assert!(kb.matches("shift+up", "tui.editor.selectUp"));
  assert!(kb.matches("shift+ctrl+left", "tui.editor.selectWordLeft"));
  assert!(kb.matches("shift+home", "tui.editor.selectLineStart"));
  assert!(kb.matches("shift+ctrl+home", "tui.editor.selectDocStart"));
}
