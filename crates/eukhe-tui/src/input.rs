use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::sequence_guard::SequenceGuard;

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};

struct Reader {
  handle: std::thread::JoinHandle<()>,
  stop: Arc<AtomicBool>,
  /// The event source's wake handle: `None` only when the source failed
  /// to initialize (no controlling tty) -- the reader keeps a bounded
  /// poll then, because nothing can break its park.
  waker: Option<crossterm::event::Waker>,
}

/// The reader of the previous TUI surface in this process, if any.
static PREVIOUS_READER: Mutex<Option<Reader>> = Mutex::new(None);

/// The bounded-poll cadence for the windows where the reader must share
/// crossterm's process-global event-reader lock with another bounded
/// poller: the kitty probe looks for its reply every 1ms through its
/// 250ms answer window and closes it with one look that waits for the
/// lock without a time limit (the crossterm fork's patch), so the reader
/// keeps a bounded poll while the query is in flight -- an indefinite
/// park would hold the lock, starve the probe's looks and stall its
/// closing look until the next keystroke. Also the fallback
/// cadence when no wake handle exists (a source that failed to open the
/// tty).
const POLL_TIMEOUT_MS: u64 = 10;

/// Stop the running reader and join it (the external-editor handoff):
/// unlike a surface switch, the reader must be GONE before the child
/// editor runs -- it keeps polling the tty and would steal the editor's
/// keystrokes and terminal query replies. The stop goes through
/// [`request_reader_stop`]: the #3126 reader parks edge-driven (its
/// waker breaks an indefinite park), so the flag's release store plus
/// the wake is the one stop sequence -- the flag alone would never wake
/// a parked poll -- and the entry is then taken and joined.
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

/// Flag the previous surface's reader for stop and break its park: the
/// flagged reader observes the flag at its loop top, so the wake is what
/// turns a parked (indefinite) poll into a prompt exit. The teardown
/// paths call this BEFORE any drain that polls crossterm directly (the
/// drain must own the reader lock), and the next surface's reader spawn
/// joins the already-exited thread, so a surface switch never waits on a
/// poll tick and a dying reader cannot steal a keypress aimed at the new
/// surface.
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

/// One input unit for the paste-aware reader: a parsed terminal event or a
/// coalesced marker-less keystroke burst (the TS raw multiline-paste
/// heuristic; the payload keeps the burst's Enter keys as `\n`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReaderInput {
  Event(Event),
  BurstPaste(String),
}

/// Start the terminal input reader: whole terminal writes that look like
/// multi-line pastes (a marker-less burst with text on both sides of a
/// newline) are delivered as one [`ReaderInput::BurstPaste`]; everything
/// else arrives event by event. `on_input` returning `false` stops the
/// reader (the caller stops it when its channel dies). The reader from the
/// previous surface is stopped and joined first so it cannot steal events
/// from the new one.
///
/// The shared reader body: one reader per process, joined across surfaces.
/// Each chunk -- one terminal write -- is repaired and classified before
/// any of it reaches the surface: the macOS-Terminal meta repair
/// ([`merge_legacy_meta_escapes`]) rewrites the wrapped double-ESC
/// shapes first (the [`SequenceGuard`] would otherwise hold their `Esc`
/// head), the guard reassembles partial sequences into key events, and
/// [`forward`] passes the TS dispatch filters
/// ([`filter_enhanced_key_events`]) when it delivers.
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

/// Deliver one drained round to the surface: a whole-write burst that
/// reconstructs to marker-less multi-line text coalesces into one
/// [`ReaderInput::BurstPaste`] (the TS raw-paste heuristic); everything
/// else passes the TS dispatch filters ([`filter_enhanced_key_events`])
/// and forwards event by event. Returns `false` when the surface stopped
/// the reader.
fn forward(events: Vec<Event>, on_input: &mut dyn FnMut(ReaderInput) -> bool) -> bool {
  // Each event contributes at most one character: text, newline, text
  // needs at least three. A non-text event disqualifies the whole write.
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

/// The TS enhanced-key dispatch filters, applied to one terminal write:
///
/// - Key releases are dropped before any surface sees them (TS tui.ts:
///   `isKeyRelease(data) && !focusedComponent.wantsKeyRelease` -- no TS
///   surface opts in, and this port ships none either).
/// - The kitty-printable dedup (TS `StdinBuffer`
///   `pendingKittyPrintableCodepoint`, stdin-buffer.ts:307): a
///   duplicate-reporting kitty terminal sends BOTH the bare CSI-u form
///   and the raw character for one keypress (Italian-style layouts, TS
///   #3780). The patched crossterm stamps the bare `CSI <cp> u` form
///   with `KeyEventState::BARE_CSI_U` (both encodings otherwise parse to
///   the same `Char` press), so -- like TS, which sets the pending only
///   from an actual CSI-u form -- only a raw press right after a bare
///   CSI-u press of the same character is dropped. Two raw presses of
///   one character are always two keypresses: a fast typist, or a
///   terminal writing typed text in one burst without bracketed paste,
///   delivers `aa` / `--` / `00` in one write. The provenance stamp is
///   stripped before delivery, so surfaces see the plain event.
///
/// The pending state is chunk-local (a keypress report never spans
/// terminal writes).
fn filter_enhanced_key_events(mut events: Vec<Event>) -> Vec<Event> {
  let mut pending = None;
  events.retain_mut(|event| {
    if is_key_release(event) {
      pending = None;
      return false;
    }
    let bare_csi_u = take_bare_csi_u(event);
    let plain_press = plain_press_char(event);
    // The raw-text duplicate of the bare CSI-u form (one keypress).
    let duplicate = !bare_csi_u && plain_press.is_some_and(|c| pending == Some(c));
    pending = plain_press.filter(|_| bare_csi_u);
    !duplicate
  });
  events
}

/// Strip the patched crossterm's `BARE_CSI_U` provenance stamp from a key
/// event, reporting whether it was present.
fn take_bare_csi_u(event: &mut Event) -> bool {
  let Event::Key(key) = event else {
    return false;
  };
  let bare = key.state.contains(KeyEventState::BARE_CSI_U);
  key.state.remove(KeyEventState::BARE_CSI_U);
  bare
}

/// macOS-Terminal legacy-meta repair (TS `matchesKey`'s double-ESC branch,
/// keys.ts:788): with "use option as meta key" the terminal wraps the whole
/// sequence in an extra ESC -- Option+Up arrives as `ESC ESC [ A`. crossterm
/// folds that byte stream into `Esc` + literal `[` + a SHIFT-ed letter (its
/// ESC branch consumes the second ESC and re-parses the rest byte by byte),
/// so the option identity is lost: the escape fires the interrupt ladder and
/// `[A` types into the editor. TS matches the wrapped form byte-wise (strip
/// "alt" from the key id, match the rest), so Option+Up browses the queue.
///
/// This pass rebuilds the wrapped identity from one terminal write's events:
/// an `Esc` press followed by `Char('[')`/`Char('O')` and a body that
/// reassembles into a known legacy CSI/SS3 sequence decodes back to the
/// inner key with ALT added. The shape cannot come from typed input (a
/// keypress never spans writes; ESC `[` letter as one write is exactly the
/// wrapped encoding), so the repair never steals a real escape press.
/// Inactive while the kitty protocol is active: those terminals report
/// option-modified keys natively and never send the double-ESC form. A tail
/// that does not decode stays untouched.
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
      // Not a wrapped sequence: keep the escape (and re-scan the rest).
      out.push(event);
    }
  }
  out
}

/// The repair's head: a bare `Esc` press (the meta wrapper ESC; the inner
/// sequence's own bytes follow as folded `Char` events).
///
/// Decode the wrapped body -- the sequence's remaining bytes, which crossterm
/// folded into plain (symbols, digits) and SHIFT-synthesized (uppercase
/// letters) `Char` presses. Returns the consumed event count and the inner
/// key WITHOUT the meta ALT (the caller adds it); `None` when the tail is
/// not a known legacy sequence.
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
    // SS3 closes on its one designator; CSI closes on a letter, `~`,
    // or the rxvt `$`/`^` modifier-designator final byte.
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

/// The inner legacy sequence (`ESC` + the body): the same forms crossterm
/// parses natively without the wrapper, so the decoded identity matches the
/// unwrapped byte stream (TS strips the meta ESC and matches the rest).
fn decode_legacy_meta_sequence(body: &[char]) -> Option<KeyEvent> {
  let (code, modifiers) = match body {
    ['O', fin @ ('P' | 'Q' | 'R' | 'S')] => (
      crate::sequence_guard::final_key_code(*fin as u8)?,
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
    // rxvt-style ctrl-modified tilde finals (TS keys.ts
    // LEGACY_CTRL_SEQUENCES, the `$`/`^` complement rows).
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
  crate::sequence_guard::cursor_key_code(u8::try_from(final_char).ok()?)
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

/// `ESC [ 1;<m><final>` and `ESC [ <n>;<m>~` (the xterm modifier parameter,
/// m-1 a bitfield: 1 shift, 2 alt, 4 ctrl). The alt bit is the meta wrapper
/// itself, so only modifier values without it decode (1 plain, 2 shift,
/// 5 ctrl, 6 shift+ctrl) -- with alt in the parameter TS's strip-and-match
/// never finds a key either. Kept to the finals the product binds.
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

/// A key release event (kitty event type 3; TS tui.ts drops them at
/// dispatch unless the focused component opts in).
fn is_key_release(event: &Event) -> bool {
  matches!(
      event,
      Event::Key(key) if key.kind == KeyEventKind::Release
  )
}

/// The event shape the kitty CSI-u plain-printable form and its raw-text
/// duplicate both parse to: an unmodified character press (the TS
/// `parseUnmodifiedKittyPrintableCodepoint` regex admits only
/// modifier-free, event-type-free sequences, so lock states -- which ride
/// the modifier mask -- never join the dedup).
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

/// The plain-text contribution of one event for a marker-less burst: the
/// bytes a paste carries, reconstructed for the editor's paste filter.
/// Enter is `\r` and Ctrl+letters are their control bytes, so the payload
/// byte-matches the terminal stream and `normalize_text` folds CRLF/CR the
/// same way the TS editor does. Anything else -- mouse reports, resize,
/// escape sequences, alt/shift-modified keys, key releases -- marks the
/// burst as not a raw paste (TS `isRawMultilinePaste` bails on any escape
/// byte).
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

/// TS `isRawMultilinePaste`: the chunk must carry text on both sides of a
/// newline run -- a leading or trailing Enter alone is ordinary key input,
/// not evidence of a multi-line paste.
fn is_raw_multiline_paste(text: &str) -> bool {
  text.trim_matches(['\n', '\r']).contains(['\n', '\r'])
}

#[cfg(test)]
#[path = "input_tests.rs"]
mod tests;
