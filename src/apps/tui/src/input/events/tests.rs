use super::*;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

fn key(code: KeyCode, modifiers: KeyModifiers) -> Event {
  Event::Key(KeyEvent::new(code, modifiers))
}

#[test]
fn printable_text_reconstructs_the_pasted_bytes() {
  use KeyModifiers as M;
  // Plain characters (typed and pasted).
  assert_eq!(printable_text(&key(KeyCode::Char('a'), M::NONE)), Some('a'));
  assert_eq!(
    printable_text(&key(KeyCode::Char('A'), M::SHIFT)),
    Some('A')
  );
  // Enter is CR and Tab is TAB: the editor's paste filter folds them.
  assert_eq!(printable_text(&key(KeyCode::Enter, M::NONE)), Some('\r'));
  assert_eq!(printable_text(&key(KeyCode::Tab, M::NONE)), Some('\t'));
  // Ctrl+letters are the control bytes of the stream (LF is Ctrl+J);
  // handle_paste drops the non-newline ones, TS parity.
  assert_eq!(
    printable_text(&key(KeyCode::Char('j'), M::CONTROL)),
    Some('\n')
  );
  assert_eq!(
    printable_text(&key(KeyCode::Char('I'), M::CONTROL)),
    Some('\t')
  );
}

#[test]
fn printable_text_rejects_non_paste_keys() {
  use KeyModifiers as M;
  // Modified and special keys never join a paste burst.
  assert_eq!(printable_text(&key(KeyCode::Enter, M::SHIFT)), None);
  assert_eq!(printable_text(&key(KeyCode::Char('a'), M::ALT)), None);
  assert_eq!(printable_text(&key(KeyCode::Char('a'), M::SHIFT)), None);
  assert_eq!(printable_text(&key(KeyCode::Left, M::CONTROL)), None);
  assert_eq!(printable_text(&key(KeyCode::Esc, M::NONE)), None);
  // Mouse and resize events break the burst (TS bails on any ESC).
  assert_eq!(printable_text(&Event::Resize(80, 24)), None);
}

fn press(c: char) -> Event {
  Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
}

fn key_with_kind(code: KeyCode, modifiers: KeyModifiers, kind: KeyEventKind) -> Event {
  Event::Key(KeyEvent::new_with_kind(code, modifiers, kind))
}

/// Key releases never reach a surface (TS tui.ts: the focused
/// component must opt in with wantsKeyRelease; no surface does).
#[test]
fn key_releases_are_dropped_in_both_kitty_modes() {
  let release = key_with_kind(
    KeyCode::Char('a'),
    KeyModifiers::NONE,
    KeyEventKind::Release,
  );
  let up_release = key_with_kind(KeyCode::Up, KeyModifiers::NONE, KeyEventKind::Release);
  let ctrl_c_release = key_with_kind(
    KeyCode::Char('c'),
    KeyModifiers::CONTROL,
    KeyEventKind::Release,
  );
  let chunk = vec![press('a'), release, up_release, ctrl_c_release, press('b')];
  let filtered = filter_enhanced_key_events(chunk);
  let ids: Vec<String> = filtered
    .iter()
    .map(|event| {
      let Event::Key(key) = event else {
        unreachable!()
      };
      crate::input::keys::key_event_to_id(key).unwrap()
    })
    .collect();
  assert_eq!(ids, vec!["a", "b"]);
}

/// A plain press in the bare kitty `CSI <cp> u` form, as the patched
/// crossterm parses it (stamped with its `BARE_CSI_U` provenance).
fn bare_csi_u(c: char) -> Event {
  Event::Key(KeyEvent::new_with_kind_and_state(
    KeyCode::Char(c),
    KeyModifiers::NONE,
    KeyEventKind::Press,
    KeyEventState::BARE_CSI_U,
  ))
}

/// The kitty-printable dedup (TS #3780): a duplicate-reporting kitty
/// terminal sends `CSI 97u` followed by the raw character for ONE
/// keypress; the pair collapses to one plain press (the provenance
/// stamp stripped). TS's pending semantics hold: after a drop the
/// pending clears, so `CSI 97u a a` renders as two.
#[test]
fn kitty_printable_duplicates_collapse_within_a_chunk() {
  // `CSI 64u` + `@` (the TS regression case): one press.
  assert_eq!(
    filter_enhanced_key_events(vec![bare_csi_u('@'), press('@')]),
    vec![press('@')]
  );
  // `CSI 97u a a`: pending clears after the drop.
  assert_eq!(
    filter_enhanced_key_events(vec![bare_csi_u('a'), press('a'), press('a')]),
    vec![press('a'), press('a')]
  );
  // Two bare reports are two keypresses (a report-all-keys
  // terminal), and the second re-arms the pending.
  assert_eq!(
    filter_enhanced_key_events(vec![bare_csi_u('a'), bare_csi_u('a'), press('a')]),
    vec![press('a'), press('a')]
  );
  // A non-matching char after the CSI-u form is kept (TS: the
  // pending only matches the same codepoint).
  assert_eq!(
    filter_enhanced_key_events(vec![bare_csi_u('a'), press('b')]),
    vec![press('a'), press('b')]
  );
  // A modified press never joins the dedup (TS: the regex admits
  // only modifier-free sequences -- `CSI 97;5u` is ctrl+a).
  let ctrl_a = key_with_kind(
    KeyCode::Char('a'),
    KeyModifiers::CONTROL,
    KeyEventKind::Press,
  );
  assert_eq!(
    filter_enhanced_key_events(vec![ctrl_a.clone(), press('a')]),
    vec![ctrl_a, press('a')]
  );
  let repeat = key_with_kind(KeyCode::Char('a'), KeyModifiers::NONE, KeyEventKind::Repeat);
  assert_eq!(
    filter_enhanced_key_events(vec![bare_csi_u('a'), repeat.clone(), press('a')]),
    vec![press('a'), repeat, press('a')]
  );
  // A release between the pair breaks it (releases are dropped,
  // the pending never spans them).
  let release = key_with_kind(
    KeyCode::Char('a'),
    KeyModifiers::NONE,
    KeyEventKind::Release,
  );
  assert_eq!(
    filter_enhanced_key_events(vec![bare_csi_u('a'), release, press('a')]),
    vec![press('a'), press('a')]
  );
  // Lock states ride the modifier mask in CSI-u (`CSI 97;65u`):
  // not the bare form, so TS never dedups them.
  let caps_lock = Event::Key(KeyEvent::new_with_kind_and_state(
    KeyCode::Char('a'),
    KeyModifiers::NONE,
    KeyEventKind::Press,
    KeyEventState::CAPS_LOCK,
  ));
  assert_eq!(
    filter_enhanced_key_events(vec![caps_lock.clone(), press('a')]),
    vec![caps_lock, press('a')]
  );
}

/// Regression: a terminal that writes typed text to the pty as one
/// burst without bracketed paste (`herdr pane send-text`, a fast
/// typist over a slow link) delivers repeated characters as raw
/// presses in one chunk. With the kitty protocol active the dedup
/// used to treat every identical raw pair as a CSI-u twin, so
/// `--size` arrived as `-size`, `300` as `30`, `essay` as `esay`.
#[test]
fn raw_repeated_characters_in_one_kitty_burst_all_arrive() {
  let _guard = crate::terminal::enhanced_keys::TEST_STATE_LOCK
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  crate::terminal::enhanced_keys::set_kitty_active_for_tests(true);
  let typed = "aabb--x 300 essay different";
  let mut delivered = Vec::new();
  let keep_going = forward(typed.chars().map(press).collect(), &mut |input| {
    delivered.push(input);
    true
  });
  crate::terminal::enhanced_keys::set_kitty_active_for_tests(false);
  assert!(keep_going);
  assert_eq!(
    delivered,
    typed
      .chars()
      .map(|c| ReaderInput::Event(press(c)))
      .collect::<Vec<_>>()
  );
}

#[test]
fn a_plain_multiline_char_burst_still_coalesces_into_a_paste() {
  let outputs = vec![
    key(KeyCode::Char('x'), KeyModifiers::NONE),
    key(KeyCode::Enter, KeyModifiers::NONE),
    key(KeyCode::Char('y'), KeyModifiers::NONE),
  ];
  assert_eq!(
    collect_forwarded(outputs),
    vec![ReaderInput::BurstPaste("x\ry".into())]
  );
}

/// `forward` against a capturing sink (the paste-aware surface).
fn collect_forwarded(outputs: Vec<Event>) -> Vec<ReaderInput> {
  let mut inputs = Vec::new();
  let ok = forward(outputs, &mut |input| {
    inputs.push(input);
    true
  });
  assert!(ok);
  inputs
}

#[test]
fn multiline_shape_needs_text_on_both_sides() {
  assert!(is_raw_multiline_paste("alpha\nbeta\ngamma"));
  assert!(is_raw_multiline_paste("alpha\n\n\nbeta"));
  assert!(is_raw_multiline_paste("a\nb\n"));
  // CR from the terminal and CRLF chunks fold the same way.
  assert!(is_raw_multiline_paste("alpha\rbeta"));
  assert!(is_raw_multiline_paste("alpha\r\nbeta"));
  // A lone Enter -- even several -- is ordinary key input.
  assert!(!is_raw_multiline_paste("\n"));
  assert!(!is_raw_multiline_paste("alpha\n"));
  assert!(!is_raw_multiline_paste("\nalpha"));
  assert!(!is_raw_multiline_paste("alpha"));
  assert!(!is_raw_multiline_paste(""));
}

// --- legacy meta-escape repair (TS matchesKey's double-ESC branch) ---

fn shift_press(c: char) -> Event {
  Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::SHIFT))
}

fn ids_of(events: &[Event]) -> Vec<String> {
  events
    .iter()
    .map(|event| match event {
      Event::Key(key) => {
        crate::input::keys::key_event_to_id(key).unwrap_or_else(|| "<unmapped>".to_string())
      }
      other => format!("<{other:?}>"),
    })
    .collect()
}

/// macOS Terminal with "use option as meta key": Option+Up arrives as
/// `ESC ESC [ A` - crossterm folds it into Esc + `[` + SHIFT-ed `A` in
/// one write, and the repair rebuilds the Alt+Up identity (the TS
/// strip-alt match), so the queue browse opens instead of the escape
/// firing the interrupt ladder.
#[test]
fn wrapped_meta_escape_rebuilds_alt_arrows() {
  let _guard = crate::terminal::enhanced_keys::TEST_STATE_LOCK
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  crate::terminal::enhanced_keys::set_kitty_active_for_tests(false);
  let merged = merge_legacy_meta_escapes(vec![
    Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
    press('['),
    shift_press('A'),
  ]);
  assert_eq!(ids_of(&merged), vec!["alt+up".to_string()]);

  let merged = merge_legacy_meta_escapes(vec![
    Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
    press('O'),
    shift_press('B'),
  ]);
  assert_eq!(ids_of(&merged), vec!["alt+down".to_string()]);
}

/// The xterm modifier parameter inside the wrapper: 1 plain, 2 shift,
/// 5 ctrl, 6 shift+ctrl decode (TS's strip-alt match accepts exactly
/// these); 3/4/7/8 carry the alt bit IN the parameter, which TS's
/// stripped key id can never match, so the chunk stays untouched.
#[test]
fn wrapped_modifier_parameters_decode_like_ts() {
  let _guard = crate::terminal::enhanced_keys::TEST_STATE_LOCK
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  crate::terminal::enhanced_keys::set_kitty_active_for_tests(false);
  let wrapped = |body: &[char]| {
    let mut events = vec![Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))];
    for (index, c) in body.iter().enumerate() {
      let uppercase_last = index == body.len() - 1 && c.is_ascii_uppercase();
      events.push(if uppercase_last {
        shift_press(*c)
      } else {
        press(*c)
      });
    }
    merge_legacy_meta_escapes(events)
  };
  assert_eq!(ids_of(&wrapped(&['[', '1', ';', '1', 'A']))[0], "alt+up");
  assert_eq!(
    ids_of(&wrapped(&['[', '1', ';', '2', 'A']))[0],
    "shift+alt+up"
  );
  assert_eq!(
    ids_of(&wrapped(&['[', '1', ';', '5', 'A']))[0],
    "ctrl+alt+up"
  );
  assert_eq!(
    ids_of(&wrapped(&['[', '1', ';', '6', 'A']))[0],
    "shift+ctrl+alt+up"
  );
  // Alt-bit parameter values: TS matches nothing either - the escape
  // and the folded characters survive as-is.
  let untouched = wrapped(&['[', '1', ';', '3', 'A']);
  assert_eq!(untouched.len(), 6);
  assert!(matches!(untouched[0], Event::Key(ref k) if k.code == KeyCode::Esc));
}

/// rxvt-family rows inside the wrapper: shift+arrows (`\x1b[a`),
/// ctrl+arrows over SS3 (`\x1bOa`), the `$`/`^` tilde complements, and
/// the home/end alternates - the TS `LEGACY_SHIFT/CTRL/KEY` rows its
/// strip-and-match still reaches through the wrapper.
#[test]
fn wrapped_rxvt_modifier_rows_decode() {
  let _guard = crate::terminal::enhanced_keys::TEST_STATE_LOCK
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  crate::terminal::enhanced_keys::set_kitty_active_for_tests(false);
  let wrapped = |body: &[char]| {
    let mut events = vec![Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))];
    for (index, c) in body.iter().enumerate() {
      let uppercase_last = index == body.len() - 1 && c.is_ascii_uppercase();
      events.push(if uppercase_last {
        shift_press(*c)
      } else {
        press(*c)
      });
    }
    merge_legacy_meta_escapes(events)
  };
  assert_eq!(ids_of(&wrapped(&['[', 'a']))[0], "shift+alt+up");
  assert_eq!(ids_of(&wrapped(&['[', 'd']))[0], "shift+alt+left");
  assert_eq!(ids_of(&wrapped(&['O', 'a']))[0], "ctrl+alt+up");
  assert_eq!(ids_of(&wrapped(&['[', '5', '$']))[0], "shift+alt+pageUp");
  assert_eq!(ids_of(&wrapped(&['[', '3', '^']))[0], "ctrl+alt+delete");
  assert_eq!(ids_of(&wrapped(&['[', '7', '~']))[0], "alt+home");
}

/// A real escape press is never stolen: a bare Esc, an Esc followed by
/// typed text, and an incomplete tail all pass through unchanged (the
/// wrapped shape - ESC `[` letter as ONE write - never comes from
/// typing).
#[test]
fn typed_escapes_survive_the_repair() {
  let _guard = crate::terminal::enhanced_keys::TEST_STATE_LOCK
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  crate::terminal::enhanced_keys::set_kitty_active_for_tests(false);
  let esc = Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
  assert_eq!(merge_legacy_meta_escapes(vec![esc.clone()]).len(), 1);
  let mixed = merge_legacy_meta_escapes(vec![esc.clone(), press('x')]);
  assert_eq!(ids_of(&mixed), vec!["escape".to_string(), "x".to_string()]);
  let incomplete = merge_legacy_meta_escapes(vec![esc, press('[')]);
  assert_eq!(incomplete.len(), 2);
  assert!(matches!(incomplete[0], Event::Key(ref k) if k.code == KeyCode::Esc));
}

/// A malformed wrapped tail with a multi-byte character before its last
/// char is rejected, not a panic: the chunk passes through untouched.
#[test]
fn malformed_non_ascii_wrapped_tail_stays_untouched() {
  let _guard = crate::terminal::enhanced_keys::TEST_STATE_LOCK
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  crate::terminal::enhanced_keys::set_kitty_active_for_tests(false);
  let chunk = vec![
    Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
    press('['),
    press(';'),
    press('я'),
    press(';'),
  ];
  assert_eq!(merge_legacy_meta_escapes(chunk.clone()), chunk);
}

/// Inactive under the kitty protocol: those terminals report
/// option-modified keys natively and never send the double-ESC form.
#[test]
fn kitty_mode_disables_the_meta_repair() {
  let _guard = crate::terminal::enhanced_keys::TEST_STATE_LOCK
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  crate::terminal::enhanced_keys::set_kitty_active_for_tests(true);
  let chunk = vec![
    Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
    press('['),
    shift_press('A'),
  ];
  assert_eq!(merge_legacy_meta_escapes(chunk).len(), 3);
  crate::terminal::enhanced_keys::set_kitty_active_for_tests(false);
}

// --- the merged seam: the meta repair runs before the sequence guard ---

/// The wrapped Option+Up chunk is repaired BEFORE the guard sees it:
/// the guard would otherwise hold the wrapper's `Esc` head, reassemble
/// the inner `ESC [ A`, and synthesize plain Up -- the option identity
/// TS's double-ESC branch (keys.ts:788) rebuilds would be lost, and
/// the queue browse would move the cursor instead.
#[test]
fn the_wrapped_meta_form_passes_the_guard_with_alt_kept() {
  let _state = crate::terminal::enhanced_keys::TEST_STATE_LOCK
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  crate::terminal::enhanced_keys::set_kitty_active_for_tests(false);
  let write = vec![
    Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
    press('['),
    shift_press('A'),
  ];
  let mut guard = SequenceGuard::default();
  let now = Instant::now();
  let outputs: Vec<Event> = merge_legacy_meta_escapes(write)
    .into_iter()
    .flat_map(|event| guard.feed(event, now))
    .collect();
  assert_eq!(outputs.len(), 1, "one key, not a held head: {outputs:?}");
  let Event::Key(key) = &outputs[0] else {
    panic!("the repaired form must deliver as a key event");
  };
  assert_eq!(key.code, KeyCode::Up);
  assert_eq!(key.modifiers, KeyModifiers::ALT);
  // The repaired Alt+Up is not a bare Esc press, so nothing is held.
  assert_eq!(
    guard
      .flush_expired(now + crate::terminal::sequence_guard::HOLD)
      .len(),
    0
  );
}

/// The repair never steals the guard's held sequence: a real partial
/// read ends its write on the lone `Esc` (no decodable body beside
/// it), so the repair passes it through and the next write's
/// continuation reassembles through the guard exactly as before --
/// a split `ESC [ A` is the Up key, never `[A` typed.
#[test]
fn a_split_sequence_survives_the_repair_for_the_guard() {
  let _state = crate::terminal::enhanced_keys::TEST_STATE_LOCK
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  crate::terminal::enhanced_keys::set_kitty_active_for_tests(false);
  let mut guard = SequenceGuard::default();
  let now = Instant::now();
  let feed_write = |guard: &mut SequenceGuard, events: Vec<Event>| -> Vec<Event> {
    merge_legacy_meta_escapes(events)
      .into_iter()
      .flat_map(|event| guard.feed(event, now))
      .collect()
  };
  // Write one ends right after the ESC byte: crossterm commits the
  // lone `Esc`, the repair leaves it, the guard holds it.
  let held = feed_write(
    &mut guard,
    vec![Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))],
  );
  assert_eq!(held.len(), 0);
  // The next write carries the rest of the sequence as folded chars.
  let outputs = feed_write(&mut guard, vec![press('['), shift_press('A')]);
  assert_eq!(outputs.len(), 1, "{outputs:?}");
  let Event::Key(key) = &outputs[0] else {
    panic!("the split sequence must decode to a key event");
  };
  assert_eq!(key.code, KeyCode::Up);
  assert_eq!(key.modifiers, KeyModifiers::NONE);
  assert_eq!(
    guard
      .flush_expired(now + crate::terminal::sequence_guard::HOLD)
      .len(),
    0
  );
}

/// A >2 KB plain keystroke paste (no markers) delivers every character
/// in order whatever the chunk boundaries the tty reads cut: one
/// chunk, the 1024-byte read size and its neighbours, and the 4096
/// pty write size.
#[test]
fn a_long_typed_burst_delivers_every_character_at_any_split() {
  let _state = crate::terminal::enhanced_keys::TEST_STATE_LOCK
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  crate::terminal::enhanced_keys::set_kitty_active_for_tests(false);
  let text = format!(
    "http://localhost:53692/callback?code={}&state={}é",
    "Ab9-_".repeat(900),
    "s".repeat(43)
  );
  // crossterm's legacy parse: one press per char, SHIFT on capitals.
  let events: Vec<Event> = text
    .chars()
    .map(|c| {
      if c.is_ascii_uppercase() {
        shift_press(c)
      } else {
        press(c)
      }
    })
    .collect();
  for split in [events.len(), 1, 1023, 1024, 1025, 4095, 4096] {
    let mut guard = SequenceGuard::default();
    let now = Instant::now();
    let mut delivered = String::new();
    for chunk in events.chunks(split) {
      let outputs: Vec<Event> = merge_legacy_meta_escapes(chunk.to_vec())
        .into_iter()
        .flat_map(|event| guard.feed(event, now))
        .collect();
      for input in collect_forwarded(outputs) {
        let ReaderInput::Event(event) = input else {
          panic!("a single-line burst is not a paste: {input:?}");
        };
        delivered.push(printable_text(&event).expect("a plain character"));
      }
    }
    assert_eq!(
      guard
        .flush_expired(now + crate::terminal::sequence_guard::HOLD)
        .len(),
      0
    );
    assert_eq!(delivered, text, "split {split}");
  }
}
