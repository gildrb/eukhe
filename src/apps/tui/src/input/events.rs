use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::terminal::sequence_guard::SequenceGuard;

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
        (thread_waker.is_none() || crate::terminal::enhanced_keys::query_in_flight())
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
  if crate::terminal::enhanced_keys::kitty_active() {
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
    ['O', fin @ ('P' | 'Q' | 'R' | 'S')] => (
      crate::terminal::sequence_guard::final_key_code(*fin as u8)?,
      KeyModifiers::NONE,
    ),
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
  crate::terminal::sequence_guard::cursor_key_code(u8::try_from(final_char).ok()?)
}

fn numbered_key(number: char) -> Option<KeyCode> {
  const NUMBERED_KEYS: [(char, KeyCode); 4] = [
    ('2', KeyCode::Insert),
    ('3', KeyCode::Delete),
    ('5', KeyCode::PageUp),
    ('6', KeyCode::PageDown),
  ];
  NUMBERED_KEYS
    .iter()
    .find_map(|(bound, code)| (*bound == number).then_some(*code))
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
  if let KeyCode::Char(c) = key.code {
    Some(c)
  } else {
    None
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
mod tests;
