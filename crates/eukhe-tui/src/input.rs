use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::sequence_guard::SequenceGuard;

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};

struct Reader {
  handle: std::thread::JoinHandle<()>,
  stop: Arc<AtomicBool>,
  waker: Option<crossterm::event::Waker>,
}

static PREVIOUS_READER: Mutex<Option<Reader>> = Mutex::new(None);

const POLL_TIMEOUT_MS: u64 = 10;

pub(crate) fn stop_reader() {
  request_reader_stop();
  let reader = PREVIOUS_READER
    .lock()
    .expect("the input-reader registry lock is poisoned")
    .take();
  if let Some(reader) = reader {
    let _ = reader.handle.join();
  }
}

pub(crate) fn request_reader_stop() {
  let guard = PREVIOUS_READER
    .lock()
    .expect("the input-reader registry lock is poisoned");
  if let Some(reader) = guard.as_ref() {
    reader.request_stop();
  }
}

impl Reader {
  fn request_stop(&self) {
    self.stop.store(true, Ordering::Release);
    if let Some(waker) = self.waker.as_ref() {
      let _ = waker.wake();
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReaderInput {
  Event(Event),
  BurstPaste(String),
}

pub(crate) fn spawn_paste_aware_reader<F>(mut on_input: F)
where
  F: FnMut(ReaderInput) -> bool + Send + 'static,
{
  let mut previous = PREVIOUS_READER
    .lock()
    .expect("the input-reader registry lock is poisoned");
  if let Some(reader) = previous.take() {
    reader.request_stop();
    let _ = reader.handle.join();
  }
  let stop = Arc::new(AtomicBool::new(false));
  let thread_stop = Arc::clone(&stop);
  let waker = crossterm::event::waker();
  let thread_waker = waker.clone();
  let handle = std::thread::spawn(move || {
    let mut guard = SequenceGuard::default();
    loop {
      if thread_stop.load(Ordering::Acquire) {
        break;
      }
      let timeout = guard.poll_deadline(Instant::now()).or_else(|| {
        (thread_waker.is_none() || crate::enhanced_keys::query_in_flight())
          .then_some(Duration::from_millis(POLL_TIMEOUT_MS))
      });
      let outputs = match crossterm::event::poll_opt(timeout) {
        Ok(false) => guard.flush_expired(Instant::now()),
        Ok(true) => {
          let mut events = Vec::new();
          while !thread_stop.load(Ordering::Acquire) {
            let Ok(event) = crossterm::event::read() else {
              return;
            };
            events.push(event);
            if !matches!(crossterm::event::poll(Duration::ZERO), Ok(true)) {
              break;
            }
          }
          let events = merge_legacy_meta_escapes(events);
          let mut outputs: Vec<Event> = Vec::new();
          for event in events {
            outputs.extend(guard.feed(event, Instant::now()));
          }
          outputs
        }
        Err(_) => break,
      };
      if !forward(outputs, &mut on_input) {
        return;
      }
    }
  });
  *previous = Some(Reader {
    handle,
    stop,
    waker,
  });
}

fn forward(events: Vec<Event>, on_input: &mut dyn FnMut(ReaderInput) -> bool) -> bool {
  if events.len() >= 3 {
    let text: Option<String> = events.iter().map(printable_text).collect();
    if let Some(text) = text.filter(|text| is_raw_multiline_paste(text)) {
      return on_input(ReaderInput::BurstPaste(text));
    }
  }
  filter_enhanced_key_events(events)
    .into_iter()
    .all(|event| on_input(ReaderInput::Event(event)))
}

fn filter_enhanced_key_events(mut events: Vec<Event>) -> Vec<Event> {
  let mut pending = None;
  events.retain_mut(|event| {
    if is_key_release(event) {
      pending = None;
      return false;
    }
    let bare_csi_u = take_bare_csi_u(event);
    let plain_press = plain_press_char(event);
    let duplicate = !bare_csi_u && plain_press.is_some_and(|c| pending == Some(c));
    pending = plain_press.filter(|_| bare_csi_u);
    !duplicate
  });
  events
}

fn take_bare_csi_u(event: &mut Event) -> bool {
  let Event::Key(key) = event else {
    return false;
  };
  let bare = key.state.contains(KeyEventState::BARE_CSI_U);
  key.state.remove(KeyEventState::BARE_CSI_U);
  bare
}

fn merge_legacy_meta_escapes(events: Vec<Event>) -> Vec<Event> {
  if crate::enhanced_keys::kitty_active() {
    return events;
  }
  let mut events = events.into_iter();
  let mut out = Vec::with_capacity(events.len());
  while let Some(event) = events.next() {
    if let Some((consumed, mut key)) = decode_meta_escape(&event, events.as_slice()) {
      key.modifiers |= KeyModifiers::ALT;
      out.push(Event::Key(key));
      events.nth(consumed - 1);
    } else {
      out.push(event);
    }
  }
  out
}

fn decode_meta_escape(head: &Event, rest: &[Event]) -> Option<(usize, KeyEvent)> {
  let Event::Key(key) = head else {
    return None;
  };
  if key.code != KeyCode::Esc || key.kind != KeyEventKind::Press || !key.modifiers.is_empty() {
    return None;
  }
  let mut body = ['\0'; 16];
  for (index, event) in rest.iter().take(body.len()).enumerate() {
    let Event::Key(KeyEvent {
      kind: KeyEventKind::Press,
      code: KeyCode::Char(c),
      modifiers,
      ..
    }) = event
    else {
      break;
    };
    if !modifiers.is_empty() && !modifiers.contains(KeyModifiers::SHIFT) {
      break;
    }
    body[index] = *c;
    if index > 0
      && (body[0] == 'O'
        || (body[0] == '[' && (matches!(c, '~' | '$' | '^') || c.is_ascii_alphabetic())))
    {
      let key = decode_legacy_meta_sequence(&body[..=index])?;
      return Some((index + 1, key));
    }
  }
  None
}

fn decode_legacy_meta_sequence(body: &[char]) -> Option<KeyEvent> {
  let (code, modifiers) = match body {
    ['O', 'P'] => (KeyCode::F(1), KeyModifiers::NONE),
    ['O', 'Q'] => (KeyCode::F(2), KeyModifiers::NONE),
    ['O', 'R'] => (KeyCode::F(3), KeyModifiers::NONE),
    ['O', 'S'] => (KeyCode::F(4), KeyModifiers::NONE),
    ['[', 'Z'] => (KeyCode::BackTab, KeyModifiers::NONE),
    [prefix @ ('O' | '['), arrow @ 'a'..='d'] => {
      let modifiers = if *prefix == 'O' {
        KeyModifiers::CONTROL
      } else {
        KeyModifiers::SHIFT
      };
      (cursor_key(arrow.to_ascii_uppercase())?, modifiers)
    }
    ['O' | '[', final_char] => (cursor_key(*final_char)?, KeyModifiers::NONE),
    ['[', number, ending @ ('~' | '$' | '^')] => {
      let code = match number {
        '7' => KeyCode::Home,
        '8' => KeyCode::End,
        digit => numbered_key(*digit)?,
      };
      let modifiers = match ending {
        '$' => KeyModifiers::SHIFT,
        '^' => KeyModifiers::CONTROL,
        _ => KeyModifiers::NONE,
      };
      (code, modifiers)
    }
    ['[', rest @ ..] => decode_csi_with_modifier(rest)?,
    _ => return None,
  };
  Some(KeyEvent::new_with_kind(
    code,
    modifiers,
    KeyEventKind::Press,
  ))
}

fn cursor_key(final_char: char) -> Option<KeyCode> {
  Some(match final_char {
    'A' => KeyCode::Up,
    'B' => KeyCode::Down,
    'C' => KeyCode::Right,
    'D' => KeyCode::Left,
    'H' => KeyCode::Home,
    'F' => KeyCode::End,
    _ => return None,
  })
}

fn numbered_key(number: char) -> Option<KeyCode> {
  Some(match number {
    '2' => KeyCode::Insert,
    '3' => KeyCode::Delete,
    '5' => KeyCode::PageUp,
    '6' => KeyCode::PageDown,
    _ => return None,
  })
}

fn decode_csi_with_modifier(rest: &[char]) -> Option<(KeyCode, KeyModifiers)> {
  let (final_char, params) = rest.split_last()?;
  let params: String = params.iter().collect();
  let (number, modifier) = params.split_once(';')?;
  let modifiers = match modifier.parse::<u8>().ok()? {
    1 => KeyModifiers::NONE,
    2 => KeyModifiers::SHIFT,
    5 => KeyModifiers::CONTROL,
    6 => KeyModifiers::SHIFT | KeyModifiers::CONTROL,
    _ => return None,
  };
  let code = if *final_char == '~' {
    let [digit] = number.as_bytes() else {
      return None;
    };
    numbered_key(char::from(*digit))?
  } else {
    cursor_key(*final_char)?
  };
  Some((code, modifiers))
}

fn is_key_release(event: &Event) -> bool {
  matches!(
      event,
      Event::Key(key) if key.kind == KeyEventKind::Release
  )
}

fn plain_press_char(event: &Event) -> Option<char> {
  let Event::Key(key) = event else {
    return None;
  };
  if key.kind != KeyEventKind::Press || !key.modifiers.is_empty() || !key.state.is_empty() {
    return None;
  }
  match key.code {
    KeyCode::Char(c) => Some(c),
    _ => None,
  }
}

fn printable_text(event: &Event) -> Option<char> {
  let Event::Key(key) = event else {
    return None;
  };
  if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
    return None;
  }
  let alt_or_meta = key
    .modifiers
    .intersects(KeyModifiers::ALT | KeyModifiers::SUPER | KeyModifiers::HYPER | KeyModifiers::META);
  if alt_or_meta {
    return None;
  }
  let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
  let shift = key.modifiers.contains(KeyModifiers::SHIFT);
  match key.code {
    KeyCode::Char(c) if ctrl => control_letter(c),
    KeyCode::Char(c) if !shift || c.is_uppercase() => Some(c),
    KeyCode::Enter if !ctrl && !shift => Some('\r'),
    KeyCode::Tab if !ctrl && !shift => Some('\t'),
    _ => None,
  }
}

pub(crate) fn control_letter(c: char) -> Option<char> {
  c.is_ascii_alphabetic()
    .then(|| char::from(c.to_ascii_uppercase() as u8 - b'@'))
}

fn is_raw_multiline_paste(text: &str) -> bool {
  text.trim_matches(['\n', '\r']).contains(['\n', '\r'])
}

#[cfg(test)]
mod tests {
  use super::*;
  use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

  fn key(code: KeyCode, modifiers: KeyModifiers) -> Event {
    Event::Key(KeyEvent::new(code, modifiers))
  }

  #[test]
  fn printable_text_reconstructs_the_pasted_bytes() {
    use KeyModifiers as M;
    assert_eq!(printable_text(&key(KeyCode::Char('a'), M::NONE)), Some('a'));
    assert_eq!(
      printable_text(&key(KeyCode::Char('A'), M::SHIFT)),
      Some('A')
    );
    assert_eq!(printable_text(&key(KeyCode::Enter, M::NONE)), Some('\r'));
    assert_eq!(printable_text(&key(KeyCode::Tab, M::NONE)), Some('\t'));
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
    assert_eq!(printable_text(&key(KeyCode::Enter, M::SHIFT)), None);
    assert_eq!(printable_text(&key(KeyCode::Char('a'), M::ALT)), None);
    assert_eq!(printable_text(&key(KeyCode::Char('a'), M::SHIFT)), None);
    assert_eq!(printable_text(&key(KeyCode::Left, M::CONTROL)), None);
    assert_eq!(printable_text(&key(KeyCode::Esc, M::NONE)), None);
    assert_eq!(printable_text(&Event::Resize(80, 24)), None);
  }

  fn press(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
  }

  fn key_with_kind(code: KeyCode, modifiers: KeyModifiers, kind: KeyEventKind) -> Event {
    Event::Key(KeyEvent::new_with_kind(code, modifiers, kind))
  }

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
        crate::keys::key_event_to_id(key).unwrap()
      })
      .collect();
    assert_eq!(ids, vec!["a", "b"]);
  }

  fn bare_csi_u(c: char) -> Event {
    Event::Key(KeyEvent::new_with_kind_and_state(
      KeyCode::Char(c),
      KeyModifiers::NONE,
      KeyEventKind::Press,
      KeyEventState::BARE_CSI_U,
    ))
  }

  #[test]
  fn kitty_printable_duplicates_collapse_within_a_chunk() {
    assert_eq!(
      filter_enhanced_key_events(vec![bare_csi_u('@'), press('@')]),
      vec![press('@')]
    );
    assert_eq!(
      filter_enhanced_key_events(vec![bare_csi_u('a'), press('a'), press('a')]),
      vec![press('a'), press('a')]
    );
    assert_eq!(
      filter_enhanced_key_events(vec![bare_csi_u('a'), bare_csi_u('a'), press('a')]),
      vec![press('a'), press('a')]
    );
    assert_eq!(
      filter_enhanced_key_events(vec![bare_csi_u('a'), press('b')]),
      vec![press('a'), press('b')]
    );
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
    let release = key_with_kind(
      KeyCode::Char('a'),
      KeyModifiers::NONE,
      KeyEventKind::Release,
    );
    assert_eq!(
      filter_enhanced_key_events(vec![bare_csi_u('a'), release, press('a')]),
      vec![press('a'), press('a')]
    );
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

  #[test]
  fn raw_repeated_characters_in_one_kitty_burst_all_arrive() {
    let _guard = crate::enhanced_keys::TEST_STATE_LOCK
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    crate::enhanced_keys::set_kitty_active_for_tests(true);
    let typed = "aabb--x 300 essay different";
    let mut delivered = Vec::new();
    let keep_going = forward(typed.chars().map(press).collect(), &mut |input| {
      delivered.push(input);
      true
    });
    crate::enhanced_keys::set_kitty_active_for_tests(false);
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
    assert!(is_raw_multiline_paste("alpha\rbeta"));
    assert!(is_raw_multiline_paste("alpha\r\nbeta"));
    assert!(!is_raw_multiline_paste("\n"));
    assert!(!is_raw_multiline_paste("alpha\n"));
    assert!(!is_raw_multiline_paste("\nalpha"));
    assert!(!is_raw_multiline_paste("alpha"));
    assert!(!is_raw_multiline_paste(""));
  }

  fn shift_press(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::SHIFT))
  }

  fn ids_of(events: &[Event]) -> Vec<String> {
    events
      .iter()
      .map(|event| match event {
        Event::Key(key) => {
          crate::keys::key_event_to_id(key).unwrap_or_else(|| "<unmapped>".to_string())
        }
        other => format!("<{other:?}>"),
      })
      .collect()
  }

  #[test]
  fn wrapped_meta_escape_rebuilds_alt_arrows() {
    let _guard = crate::enhanced_keys::TEST_STATE_LOCK
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    crate::enhanced_keys::set_kitty_active_for_tests(false);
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

  #[test]
  fn wrapped_modifier_parameters_decode_like_ts() {
    let _guard = crate::enhanced_keys::TEST_STATE_LOCK
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    crate::enhanced_keys::set_kitty_active_for_tests(false);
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
    let untouched = wrapped(&['[', '1', ';', '3', 'A']);
    assert_eq!(untouched.len(), 6);
    assert!(matches!(untouched[0], Event::Key(ref k) if k.code == KeyCode::Esc));
  }

  #[test]
  fn wrapped_rxvt_modifier_rows_decode() {
    let _guard = crate::enhanced_keys::TEST_STATE_LOCK
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    crate::enhanced_keys::set_kitty_active_for_tests(false);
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

  #[test]
  fn typed_escapes_survive_the_repair() {
    let _guard = crate::enhanced_keys::TEST_STATE_LOCK
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    crate::enhanced_keys::set_kitty_active_for_tests(false);
    let esc = Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(merge_legacy_meta_escapes(vec![esc.clone()]).len(), 1);
    let mixed = merge_legacy_meta_escapes(vec![esc.clone(), press('x')]);
    assert_eq!(ids_of(&mixed), vec!["escape".to_string(), "x".to_string()]);
    let incomplete = merge_legacy_meta_escapes(vec![esc, press('[')]);
    assert_eq!(incomplete.len(), 2);
    assert!(matches!(incomplete[0], Event::Key(ref k) if k.code == KeyCode::Esc));
  }

  #[test]
  fn malformed_non_ascii_wrapped_tail_stays_untouched() {
    let _guard = crate::enhanced_keys::TEST_STATE_LOCK
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    crate::enhanced_keys::set_kitty_active_for_tests(false);
    let chunk = vec![
      Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
      press('['),
      press(';'),
      press('я'),
      press(';'),
    ];
    assert_eq!(merge_legacy_meta_escapes(chunk.clone()), chunk);
  }

  #[test]
  fn kitty_mode_disables_the_meta_repair() {
    let _guard = crate::enhanced_keys::TEST_STATE_LOCK
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    crate::enhanced_keys::set_kitty_active_for_tests(true);
    let chunk = vec![
      Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
      press('['),
      shift_press('A'),
    ];
    assert_eq!(merge_legacy_meta_escapes(chunk).len(), 3);
    crate::enhanced_keys::set_kitty_active_for_tests(false);
  }

  #[test]
  fn the_wrapped_meta_form_passes_the_guard_with_alt_kept() {
    let _state = crate::enhanced_keys::TEST_STATE_LOCK
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    crate::enhanced_keys::set_kitty_active_for_tests(false);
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
    assert_eq!(
      guard.flush_expired(now + crate::sequence_guard::HOLD).len(),
      0
    );
  }

  #[test]
  fn a_split_sequence_survives_the_repair_for_the_guard() {
    let _state = crate::enhanced_keys::TEST_STATE_LOCK
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    crate::enhanced_keys::set_kitty_active_for_tests(false);
    let mut guard = SequenceGuard::default();
    let now = Instant::now();
    let feed_write = |guard: &mut SequenceGuard, events: Vec<Event>| -> Vec<Event> {
      merge_legacy_meta_escapes(events)
        .into_iter()
        .flat_map(|event| guard.feed(event, now))
        .collect()
    };
    let held = feed_write(
      &mut guard,
      vec![Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))],
    );
    assert_eq!(held.len(), 0);
    let outputs = feed_write(&mut guard, vec![press('['), shift_press('A')]);
    assert_eq!(outputs.len(), 1, "{outputs:?}");
    let Event::Key(key) = &outputs[0] else {
      panic!("the split sequence must decode to a key event");
    };
    assert_eq!(key.code, KeyCode::Up);
    assert_eq!(key.modifiers, KeyModifiers::NONE);
    assert_eq!(
      guard.flush_expired(now + crate::sequence_guard::HOLD).len(),
      0
    );
  }

  #[test]
  fn a_long_typed_burst_delivers_every_character_at_any_split() {
    let _state = crate::enhanced_keys::TEST_STATE_LOCK
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    crate::enhanced_keys::set_kitty_active_for_tests(false);
    let text = format!(
      "http://localhost:53692/callback?code={}&state={}é",
      "Ab9-_".repeat(900),
      "s".repeat(43)
    );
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
        guard.flush_expired(now + crate::sequence_guard::HOLD).len(),
        0
      );
      assert_eq!(delivered, text, "split {split}");
    }
  }
}
