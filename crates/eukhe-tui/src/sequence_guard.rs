//! Escape-sequence guard over the reader's event seam (TS `StdinBuffer`).
//!
//! crossterm owns the tty bytes and their parser, and its 0.28 reader
//! commits a lone trailing `ESC` the moment an OS read ends on it:
//! `Parser::advance` passes `more = read_count == TTY_BUFFER_SIZE`, so
//! every partial-read tail parses `ESC` with no bytes after it, and
//! `parse_event(b"\x1b", more=false)` yields an `Esc` press. The sequence
//! that `ESC` opened then arrives in the next read and parses
//! byte-by-byte as plain `Char` presses -- during a mouse drag that is the
//! body of an SGR report (`[<64;20;5M`), the "random escape sequences"
//! users have seen land inside the editor.
//!
//! TS never commits that early: `StdinBuffer` holds a trailing `ESC`
//! until the next chunk either completes the sequence (within a 10 ms
//! window) or proves it stood alone, and only complete sequences reach
//! the key parser -- unknown ones are dropped, never typed. This module
//! ports that discipline onto the events crossterm emits:
//!
//! - a bare `Esc` press is held for [`HOLD`] (TS `StdinBuffer.timeout`);
//! - continuation bytes reassemble the sequence; a complete one is
//!   classified before any text insertion: an SGR wheel report becomes
//!   the scroll event crossterm's own single-read parse would have
//!   produced (the fullscreen surfaces scroll on it), every other
//!   SGR/X10/rxvt mouse report is consumed whole, recognized key
//!   sequences synthesize their crossterm event, and everything else is
//!   consumed (dropped);
//! - a sequence still incomplete at the deadline is dropped whole -- the
//!   editor never sees escape bytes as text;
//! - a held `Esc` that nothing continues flushes as the key press.

use std::time::{Duration, Instant};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers, MouseButton, MouseEvent,
    MouseEventKind,
};

/// TS `StdinBuffer.timeout`: how long a lone `ESC` (or a half-assembled
/// sequence) waits for its continuation before flushing.
pub(crate) const HOLD: Duration = Duration::from_millis(10);

/// One held `ESC` and the sequence reassembled behind it, if any.
struct PendingEscape {
    /// The committed `Esc` press; re-emitted when nothing continues it.
    head: KeyEvent,
    /// The reassembled bytes so far, the opening `ESC` included.
    assembled: Vec<u8>,
    /// The event that carried the first continuation byte: the
    /// `ESC`+single-byte forms re-emit it with `ALT` added, crossterm's
    /// own single-read parse of `\x1b<c>`.
    first: Option<Event>,
    deadline: Instant,
}

impl PendingEscape {
    /// The deadline flush: a bare held `ESC` is the key press it looked
    /// like; a half-assembled sequence is dropped whole (TS flushes the
    /// raw remainder to the parser, which drops the escape form too).
    fn flush(self) -> Vec<Event> {
        if self.assembled.len() == 1 {
            vec![Event::Key(self.head)]
        } else {
            Vec::new()
        }
    }
}

/// The reader's escape guard: holds committed lone `ESC`s and reassembles
/// the sequences they opened (module docs: the TS `StdinBuffer` port).
#[derive(Default)]
pub(crate) struct SequenceGuard {
    pending: Option<PendingEscape>,
}

impl SequenceGuard {
    /// Feed one reader event; returns what to deliver in its place.
    pub(crate) fn feed(&mut self, event: Event, now: Instant) -> Vec<Event> {
        let Some(mut pending) = self.pending.take() else {
            let head = match &event {
                Event::Key(key) if is_bare_esc_press(key) => *key,
                _ => return vec![event],
            };
            self.pending = Some(PendingEscape {
                head,
                assembled: vec![0x1b],
                first: None,
                deadline: now + HOLD,
            });
            return Vec::new();
        };
        // The hold expired before this event arrived: the held `ESC`
        // already stood alone (TS's timer flushed it), so the flush goes
        // out first and the event is a fresh input -- never a
        // continuation (a late keystroke would otherwise arrive as
        // Alt+<key>).
        if now >= pending.deadline {
            let mut out = pending.flush();
            out.extend(self.feed(event, now));
            return out;
        }
        let Some(bytes) = continuation_bytes(&event) else {
            // Not a continuation: the held `ESC` stood alone (or the
            // sequence broke) -- flush it, pass the event on.
            let mut out = pending.flush();
            out.push(event);
            return out;
        };
        pending.first = Some(pending.first.take().unwrap_or(event));
        pending.assembled.extend_from_slice(&bytes);
        // TS: every chunk that extends the buffer resets the flush timeout.
        pending.deadline = now + HOLD;
        if is_complete_sequence(&pending.assembled) {
            return classify(&pending);
        }
        self.pending = Some(pending);
        Vec::new()
    }

    /// The parking wait: the remaining flush deadline while a partial
    /// sequence is held, or `None` to park until real input -- an idle
    /// wait has no tick of its own to bound.
    pub(crate) fn poll_deadline(&self, now: Instant) -> Option<Duration> {
        self.pending
            .as_ref()
            .map(|pending| pending.deadline.saturating_duration_since(now))
    }

    /// Flush whatever the deadline released.
    pub(crate) fn flush_expired(&mut self, now: Instant) -> Vec<Event> {
        let Some(pending) = self.pending.take() else {
            return Vec::new();
        };
        if now >= pending.deadline {
            return pending.flush();
        }
        self.pending = Some(pending);
        Vec::new()
    }
}

/// A bare `Esc` press: the event a committed lone-`ESC` byte produces
/// (kitty releases and repeats are never sequence heads).
fn is_bare_esc_press(key: &KeyEvent) -> bool {
    matches!(
        (key.code, key.kind, key.modifiers.is_empty()),
        (KeyCode::Esc, KeyEventKind::Press, true)
    )
}

/// The byte(s) the event stands for in the terminal stream -- the
/// continuation forms crossterm's byte parser produces after a committed
/// `ESC`. `None` flushes the held `ESC` and passes the event through.
fn continuation_bytes(event: &Event) -> Option<Vec<u8>> {
    let Event::Key(key) = event else {
        return None;
    };
    let KeyEventKind::Press = key.kind else {
        return None;
    };
    match (&key.code, key.modifiers) {
        // A bare byte's parse: uppercase bytes carry SHIFT
        // (`char_code_to_event`), everything printable is itself.
        (KeyCode::Char(c), m) if m.is_empty() || (m == KeyModifiers::SHIFT && c.is_uppercase()) => {
            Some(c.to_string().into_bytes())
        }
        (KeyCode::Char(c), m) if m == KeyModifiers::CONTROL => control_byte(*c).map(|b| vec![b]),
        (KeyCode::Enter, m) if m.is_empty() => Some(b"\r".to_vec()),
        (KeyCode::Tab, m) if m.is_empty() => Some(b"\t".to_vec()),
        (KeyCode::Backspace, m) if m.is_empty() => Some(b"\x7f".to_vec()),
        (KeyCode::Esc, m) if m.is_empty() => Some(b"\x1b".to_vec()),
        _ => None,
    }
}

/// crossterm's control-byte parse (`parse_event`), reversed: the `Char` a
/// raw control byte is reported as, with `CONTROL`. Only the forms its
/// parser produces are inverted -- `ESC` itself opens a sequence instead,
/// and the caret-notation forms (`^[`, `^\\`, ...) never survive it:
/// 0x1c-0x1f arrive as `Char('4'..='7')`, so without those rows an
/// Alt+Ctrl+digit combo after a read boundary would split wrong.
fn control_byte(c: char) -> Option<u8> {
    if c.is_ascii_lowercase() {
        return Some(c as u8 - b'a' + 1);
    }
    if c == ' ' {
        return Some(0);
    }
    ('4'..='7').contains(&c).then(|| c as u8 - b'4' + 0x1c)
}

/// TS `isCompleteSequence`: whether `data` is a complete escape sequence
/// or needs more bytes. Non-ESC payloads (plain bytes) are complete.
fn is_complete_sequence(data: &[u8]) -> bool {
    match data {
        [0x1b] => false,
        // X10 mouse report: `ESC [ M Cb Cx Cy` -- six bytes.
        [0x1b, b'[', b'M', ..] => data.len() >= 6,
        [0x1b, b'[', ..] => is_complete_csi(data),
        [0x1b, b']', ..] => ends_with_terminator(&data[1..], true),
        [0x1b, b'P' | b'_', ..] => ends_with_terminator(&data[1..], false),
        [0x1b, b'O', ..] => data.len() >= 3,
        _ => true,
    }
}

/// TS `isCompleteCsiSequence`: a CSI completes when its final byte is in
/// the 0x40-0x7E range -- except `<` payloads, which only ever complete as
/// an exact SGR mouse report, so a report split mid-numbers stays held
/// instead of completing on the first stray final byte.
fn is_complete_csi(data: &[u8]) -> bool {
    let Some(payload) = data.get(2..).filter(|payload| !payload.is_empty()) else {
        return false;
    };
    let last = payload[payload.len() - 1];
    (0x40..=0x7e).contains(&last) && (payload[0] != b'<' || is_sgr_mouse_payload(payload))
}

/// TS's SGR mouse matcher: `<cb;cx;cy` + `M|m`, three digit fields.
fn is_sgr_mouse_payload(payload: &[u8]) -> bool {
    let Some((last, body)) = payload.split_last() else {
        return false;
    };
    let Some(text) = matches!(last, b'M' | b'm')
        .then(|| body.get(1..))
        .flatten()
        .and_then(|body| std::str::from_utf8(body).ok())
    else {
        return false;
    };
    let mut fields = text.split(';');
    let (Some(a), Some(b), Some(c), None) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        return false;
    };
    [a, b, c]
        .iter()
        .all(|f| !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit()))
}

/// TS `isCompleteOscSequence` / DCS / APC: string sequences end at
/// `ESC \` (ST); OSC also accepts BEL.
fn ends_with_terminator(after_esc: &[u8], bel: bool) -> bool {
    after_esc.ends_with(b"\x1b\\") || (bel && after_esc.ends_with(b"\x07"))
}

/// Classify a complete reassembled sequence before anything can reach the
/// editor as text: wheel and left-button reports and recognized keys
/// synthesize their crossterm event, and everything else -- other mouse
/// reports, OSC/DCS/APC replies, focus and cursor reports, kitty replies,
/// paste markers, unknown forms -- is consumed.
fn classify(pending: &PendingEscape) -> Vec<Event> {
    let bytes = pending.assembled.as_slice();
    // Mouse reports (SGR, X10, rxvt `ESC [ cb ; cx ; cy M`): their
    // bodies must never reach the editor as text.
    let mouse = matches!(bytes, [0x1b, b'[', b'<', ..] | [0x1b, b'[', .., b'M'])
        || matches!(bytes, [0x1b, b'[', b'M', ..] if bytes.len() == 6);
    let event = if mouse {
        sgr_mouse(bytes)
    } else {
        classify_key(bytes, pending.first.as_ref())
    };
    event.into_iter().collect()
}

/// An SGR wheel or left-button report (`ESC [ < cb ; cx ; cy M|m`:
/// button 4 or 5 without the drag bit, or button 0 pressed, dragged or
/// released): crossterm's `parse_csi_sgr_mouse` event for it. `None` for
/// every other report.
fn sgr_mouse(bytes: &[u8]) -> Option<Event> {
    let (last, body) = bytes.strip_prefix(b"\x1b[<").and_then(<[u8]>::split_last)?;
    let text = matches!(last, b'M' | b'm')
        .then_some(body)
        .and_then(|body| std::str::from_utf8(body).ok())?;
    let mut fields = text.split(';');
    let (Some(cb), Some(column), Some(row), None) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        return None;
    };
    let (Ok(cb), Ok(column), Ok(row)) =
        (cb.parse::<u8>(), column.parse::<u16>(), row.parse::<u16>())
    else {
        return None;
    };
    let drag = cb & 0b0010_0000 != 0;
    let kind = match ((cb & 0b0000_0011) | ((cb & 0b1100_0000) >> 4), drag, *last) {
        (4, false, _) => MouseEventKind::ScrollUp,
        (5, false, _) => MouseEventKind::ScrollDown,
        (0, false, b'M') => MouseEventKind::Down(MouseButton::Left),
        (0, false, _) => MouseEventKind::Up(MouseButton::Left),
        (0, true, b'M') => MouseEventKind::Drag(MouseButton::Left),
        _ => return None,
    };
    let modifiers = [
        (0b0000_0100, KeyModifiers::SHIFT),
        (0b0000_1000, KeyModifiers::ALT),
        (0b0001_0000, KeyModifiers::CONTROL),
    ]
    .into_iter()
    .filter(|(bit, _)| cb & bit != 0)
    .fold(KeyModifiers::empty(), |modifiers, (_, modifier)| {
        modifiers | modifier
    });
    Some(Event::Mouse(MouseEvent {
        kind,
        column: column.saturating_sub(1),
        row: row.saturating_sub(1),
        modifiers,
    }))
}

/// Recognized key sequences: their crossterm event. `None` consumes the
/// sequence -- unknown sequences are dropped, never typed.
fn classify_key(bytes: &[u8], first: Option<&Event>) -> Option<Event> {
    match bytes {
        // crossterm's parse of a lone `ESC ESC`: one `Esc`.
        b"\x1b\x1b" => Some(Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))),
        // `ESC` + one character: crossterm re-parses the character's
        // bytes and adds `ALT` -- a single byte for the ASCII and control
        // forms, the whole UTF-8 character otherwise (its parser never
        // splits a character across events, so a longer tail is always
        // one character). `first` is the event that carried it. The
        // sequence openers (`[`, `]`, `P`, `_`, `O`, a second `ESC`) are
        // excluded here so they fall to their own arms below.
        [0x1b, byte, ..] if !matches!(byte, b'[' | b']' | b'P' | b'_' | b'O' | 0x1b) => match first
        {
            Some(Event::Key(key)) => {
                let mut key = *key;
                key.modifiers |= KeyModifiers::ALT;
                Some(Event::Key(key))
            }
            _ => None,
        },
        [0x1b, b'O', fin] => ss3_key(*fin),
        _ if bytes.starts_with(b"\x1b[") => csi_key(&bytes[2..]),
        _ => None,
    }
}

/// The key a CSI/SS3 final byte names: the arrows, Home/End, and the first
/// four function keys. `None` for every other byte.
fn final_key_code(fin: u8) -> Option<KeyCode> {
    [
        (b'A', KeyCode::Up),
        (b'B', KeyCode::Down),
        (b'C', KeyCode::Right),
        (b'D', KeyCode::Left),
        (b'H', KeyCode::Home),
        (b'F', KeyCode::End),
        (b'P', KeyCode::F(1)),
        (b'Q', KeyCode::F(2)),
        (b'R', KeyCode::F(3)),
        (b'S', KeyCode::F(4)),
    ]
    .into_iter()
    .find_map(|(byte, code)| (byte == fin).then_some(code))
}

/// SS3 (`ESC O <fin>`): arrows, Home/End, F1-F4.
fn ss3_key(fin: u8) -> Option<Event> {
    let code = final_key_code(fin)?;
    Some(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)))
}

/// CSI (`ESC [ <payload>`): the key forms crossterm's parser produces,
/// plus the sequences it consumes internally -- focus transitions, cursor
/// position, kitty replies, paste markers -- all consumed here so a
/// reassembled one can never reach the editor as text.
fn csi_key(payload: &[u8]) -> Option<Event> {
    let final_byte = *payload.last()?;
    let body = &payload[..payload.len() - 1];
    match final_byte {
        // `R` is a cursor-position report here, never F3: it stays out of
        // this arm and falls to the consumed tail.
        b'A'..=b'D' | b'H' | b'F' | b'P' | b'Q' | b'S' => {
            let code = final_key_code(final_byte)?;
            let (modifiers, kind) = modifier_params(body);
            Some(Event::Key(KeyEvent::new_with_kind(code, modifiers, kind)))
        }
        b'Z' => Some(Event::Key(KeyEvent::new_with_kind(
            KeyCode::BackTab,
            KeyModifiers::SHIFT,
            KeyEventKind::Press,
        ))),
        b'~' => tilde_key(body),
        // A kitty flags reply is consumed, never decoded as a key.
        b'u' => (body.first() != Some(&b'?'))
            .then(|| csi_u_key(body))
            .flatten(),
        b'I' => Some(Event::FocusGained),
        b'O' => Some(Event::FocusLost),
        // Cursor position and device attributes: crossterm parks these as
        // internal events its `read()` never yields.
        _ => None,
    }
}

/// The `1;mods(:kind)` parameter tail (crossterm's
/// `parse_csi_modifier_key_code`): an empty or `"1"`-only tail carries no
/// modifiers, a digit-only tail is the mask itself (the legacy omitted-1
/// form), and `mods:kind` carries the kitty event kind.
fn modifier_params(body: &[u8]) -> (KeyModifiers, KeyEventKind) {
    let Ok(text) = std::str::from_utf8(body) else {
        return (KeyModifiers::NONE, KeyEventKind::Press);
    };
    let mut fields = text.split(';');
    let first = fields.next().unwrap_or_default();
    let Some(mods_field) = fields.next() else {
        // `ESC [ 5 A`: the digit directly before the final byte is the
        // mask (crossterm's fallback for the omitted-1 form).
        let mask = first
            .bytes()
            .next_back()
            .filter(u8::is_ascii_digit)
            .map_or(1, |b| b - b'0');
        return (parse_modifiers(mask), KeyEventKind::Press);
    };
    let mut parts = mods_field.split(':');
    let Ok(mask) = parts.next().unwrap_or_default().parse::<u8>() else {
        return (KeyModifiers::NONE, KeyEventKind::Press);
    };
    let kind = parts
        .next()
        .and_then(|k| k.parse::<u8>().ok())
        .map_or(KeyEventKind::Press, parse_kind);
    (parse_modifiers(mask), kind)
}

/// A `mods(:kind)` parameter field (the kitty form): the modifiers, the
/// event kind, and the raw one-based mask for the lock bits. An absent or
/// unparsable mask is the no-modifier `1` (crossterm's omitted form), and
/// an absent kind is a press.
fn modifier_field(field: &str) -> (KeyModifiers, KeyEventKind, u8) {
    let mut parts = field.split(':');
    let mask = parts.next().unwrap_or_default().parse::<u8>().unwrap_or(1);
    let kind = parts
        .next()
        .and_then(|k| k.parse::<u8>().ok())
        .map_or(KeyEventKind::Press, parse_kind);
    (parse_modifiers(mask), kind, mask)
}

/// The optional `mods(:kind)` tail of a CSI parameter list: an absent one
/// is the no-modifier `1` -- no modifiers, a press, no lock bits.
fn modifier_tail(field: Option<&str>) -> (KeyModifiers, KeyEventKind, u8) {
    field.map_or((KeyModifiers::NONE, KeyEventKind::Press, 1), modifier_field)
}

/// crossterm's `parse_modifiers`: the mask is one-based (bit 1 = shift).
fn parse_modifiers(mask: u8) -> KeyModifiers {
    let mask = mask.saturating_sub(1);
    [
        (1, KeyModifiers::SHIFT),
        (2, KeyModifiers::ALT),
        (4, KeyModifiers::CONTROL),
        (8, KeyModifiers::SUPER),
        (16, KeyModifiers::HYPER),
        (32, KeyModifiers::META),
    ]
    .into_iter()
    .filter(|(bit, _)| mask & bit != 0)
    .fold(KeyModifiers::empty(), |modifiers, (_, modifier)| {
        modifiers | modifier
    })
}

fn parse_kind(kind: u8) -> KeyEventKind {
    [
        KeyEventKind::Press,
        KeyEventKind::Press,
        KeyEventKind::Repeat,
        KeyEventKind::Release,
    ]
    .get(kind as usize)
    .copied()
    .unwrap_or(KeyEventKind::Press)
}

/// The tilde forms (`ESC [ <n> (;mods(:kind)?)? ~`): navigation and
/// function keys, plus modifyOtherKeys reports (`ESC [ 27;mods;code ~`);
/// every other number (paste markers included) is consumed.
fn tilde_key(body: &[u8]) -> Option<Event> {
    let Ok(text) = std::str::from_utf8(body) else {
        return None;
    };
    let mut fields = text.split(';');
    let first = fields.next().and_then(|f| f.parse::<u8>().ok())?;
    // Ghostty uses modifyOtherKeys for Shift+Enter when Kitty is inactive.
    if first == 27 {
        let (Some(modifiers), Some(codepoint), None) =
            (fields.next(), fields.next(), fields.next())
        else {
            return None;
        };
        let (Ok(mask), Ok(codepoint)) = (modifiers.parse::<u8>(), codepoint.parse::<u32>()) else {
            return None;
        };
        let modifiers = parse_modifiers(mask);
        let c = char::from_u32(codepoint)?;
        let code = match c {
            '\r' => KeyCode::Enter,
            '\x1b' => KeyCode::Esc,
            '\t' if modifiers.contains(KeyModifiers::SHIFT) => KeyCode::BackTab,
            '\t' => KeyCode::Tab,
            '\x7f' => KeyCode::Backspace,
            c => KeyCode::Char(c),
        };
        return Some(Event::Key(KeyEvent::new(code, modifiers)));
    }
    let (modifiers, kind, _) = modifier_tail(fields.next());
    let code = match first {
        1 | 7 => KeyCode::Home,
        2 => KeyCode::Insert,
        3 => KeyCode::Delete,
        4 | 8 => KeyCode::End,
        5 => KeyCode::PageUp,
        6 => KeyCode::PageDown,
        v @ 11..=15 => KeyCode::F(v - 10),
        v @ 17..=21 => KeyCode::F(v - 11),
        v @ 23..=26 => KeyCode::F(v - 12),
        v @ 28..=29 => KeyCode::F(v - 15),
        v @ 31..=34 => KeyCode::F(v - 17),
        _ => return None,
    };
    Some(Event::Key(KeyEvent::new_with_kind(code, modifiers, kind)))
}

/// CSI-u / kitty (`ESC [ <cp>(:alt)?(;mods(:kind)?)? u`): printable
/// codepoints and the control specials, with the shifted alternate
/// resolving to the produced character. The 57xxx functional range is
/// consumed -- a split keypad report must not leak, and no surface this
/// reader feeds dispatches those keys. A bare `ESC [ <cp> u` printable
/// carries crossterm's `BARE_CSI_U` provenance like the unsplit parse
/// (the reader's kitty-printable dedup keys on it).
fn csi_u_key(body: &[u8]) -> Option<Event> {
    let Ok(text) = std::str::from_utf8(body) else {
        return None;
    };
    let mut fields = text.split(';');
    let mut codepoints = fields.next()?.split(':');
    let codepoint = codepoints.next().and_then(|c| c.parse::<u32>().ok())?;
    let (mut modifiers, kind, mask) = modifier_tail(fields.next());
    let lock_state = lock_state(mask);
    let bare_char_state = if body.iter().all(u8::is_ascii_digit) {
        KeyEventState::BARE_CSI_U
    } else {
        KeyEventState::empty()
    };
    let (mut code, state_from_keycode) = match codepoint {
        // The keypad block of the kitty functional range (crossterm
        // `translate_functional_key_code`): its characters, Enter, and
        // navigation decode exactly like the unsplit parse -- with the
        // KEYPAD state it stamps on them -- instead of vanishing on a
        // split read. TS maps the same block
        // (keys.ts KITTY_FUNCTIONAL_KEY_EQUIVALENTS).
        57399..=57408 => (
            KeyCode::Char(char::from_u32(codepoint - 57399 + u32::from(b'0')).unwrap()),
            KeyEventState::KEYPAD,
        ),
        57409..=57413 => (
            KeyCode::Char(b"./*-+"[(codepoint - 57409) as usize] as char),
            KeyEventState::KEYPAD,
        ),
        57414 => (KeyCode::Enter, KeyEventState::KEYPAD),
        57415..=57416 => (
            KeyCode::Char(b"=,"[(codepoint - 57415) as usize] as char),
            KeyEventState::KEYPAD,
        ),
        57417..=57426 => (
            [
                KeyCode::Left,
                KeyCode::Right,
                KeyCode::Up,
                KeyCode::Down,
                KeyCode::PageUp,
                KeyCode::PageDown,
                KeyCode::Home,
                KeyCode::End,
                KeyCode::Insert,
                KeyCode::Delete,
            ][(codepoint - 57417) as usize],
            KeyEventState::KEYPAD,
        ),
        0x1b => (KeyCode::Esc, KeyEventState::empty()),
        0x0d => (KeyCode::Enter, KeyEventState::empty()),
        // Raw mode is always on under this reader, so LF is not Enter
        // (crossterm's own raw-mode branch).
        0x0a => (KeyCode::Char('\n'), bare_char_state),
        0x09 if modifiers.contains(KeyModifiers::SHIFT) => {
            (KeyCode::BackTab, KeyEventState::empty())
        }
        0x09 => (KeyCode::Tab, KeyEventState::empty()),
        0x7f => (KeyCode::Backspace, KeyEventState::empty()),
        // The rest of the kitty functional range: no surface this reader
        // feeds dispatches those keys (F13+, media and modifier
        // reports -- TS drops them too), and a split report must not
        // turn into a text character.
        c if (57344..=63743).contains(&c) => return None,
        c => (KeyCode::Char(char::from_u32(c)?), bare_char_state),
    };
    let shifted = modifiers
        .contains(KeyModifiers::SHIFT)
        .then(|| codepoints.next())
        .flatten()
        .and_then(|c| c.parse::<u32>().ok())
        .and_then(char::from_u32);
    if let Some(shifted) = shifted {
        code = KeyCode::Char(shifted);
        modifiers.set(KeyModifiers::SHIFT, false);
    }
    Some(Event::Key(KeyEvent::new_with_kind_and_state(
        code,
        modifiers,
        kind,
        state_from_keycode | lock_state,
    )))
}

/// crossterm's `parse_modifiers_to_state`: the lock bits ride the mask
/// above the modifier bits -- caps lock and num lock, delivered as event
/// state.
fn lock_state(mask: u8) -> KeyEventState {
    let mask = mask.saturating_sub(1);
    [
        (64, KeyEventState::CAPS_LOCK),
        (128, KeyEventState::NUM_LOCK),
    ]
    .into_iter()
    .filter(|(bit, _)| mask & bit != 0)
    .fold(KeyEventState::empty(), |state, (_, flag)| state | flag)
}
#[cfg(test)]
mod tests;
