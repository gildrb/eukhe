use super::*;

fn ed() -> Editor {
  Editor::new()
}

#[test]
fn jump_mode() {
  let mut e = ed();
  e.set_text("hello world");
  e.move_to_line_start();
  e.handle_input("ctrl+]");
  e.handle_input("w");
  assert_eq!(e.get_cursor(), (0, 6));
}

/// A keystroke burst (typed command + Enter in one batch, the tmux
/// send-keys pattern) submits as typed: the suggestion request is
/// parked, so the dropdown never opens between the keys.
#[test]
fn typed_slash_burst_submits_as_typed() {
  let mut e = ed();
  for key in ["/", "a", "u", "t", "o"] {
    e.handle_input(key);
  }
  assert!(!e.is_showing_autocomplete(), "dropdown parks its request");
  e.handle_input("enter");
  let events = e.take_events();
  let submitted = events
    .iter()
    .filter_map(|event| {
      if let EditorEvent::Submitted(text) = event {
        Some(text.as_str())
      } else {
        None
      }
    })
    .collect::<Vec<_>>();
  assert_eq!(submitted, vec!["/auto"]);
  assert_eq!(e.get_text(), "");
}

/// A typed ZWJ family sequence lands in the buffer byte-exact (the
/// 2026-09-22 harness reproduction of the audit crash class verified
/// the editor MODEL is correct end to end: one key event per cluster
/// char, each char inserted at the cursor).
#[test]
fn typed_zwj_family_lands_intact() {
  let mut e = ed();
  for ch in "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}x".chars() {
    e.handle_input(&ch.to_string());
  }
  eprintln!("text: {:?}", e.get_text());
  eprintln!("lines: {:?}", e.lines);
  assert_eq!(
    e.get_text(),
    "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}x"
  );
}
