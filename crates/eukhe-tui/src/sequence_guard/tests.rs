use super::*;
use crossterm::event::{MouseButton, MouseEvent as CtMouse, MouseEventKind as CtMouseKind};

fn esc_press() -> Event {
  Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
}

fn char_press(c: char) -> Event {
  Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
}

fn run_guard(events: Vec<Event>) -> Vec<Event> {
  let mut guard = SequenceGuard::default();
  let mut now = Instant::now();
  let mut out = Vec::new();
  for event in events {
    out.extend(guard.feed(event, now));
    now += Duration::from_millis(1);
  }
  now += HOLD;
  out.extend(guard.flush_expired(now));
  out
}

fn sgr(button: u8, x: u16, y: u16, press: bool) -> String {
  format!("\x1b[<{button};{x};{y}{}", if press { 'M' } else { 'm' })
}

fn report_corpus() -> Vec<String> {
  vec![
    sgr(0, 13, 2, true),   // left press
    sgr(32, 14, 2, true),  // left drag
    sgr(0, 14, 2, false),  // left release
    sgr(64, 20, 5, true),  // wheel up
    sgr(65, 20, 5, true),  // wheel down
    sgr(0, 100, 30, true), // three-digit coordinates
    sgr(35, 7, 9, true),   // hover motion
    sgr(1, 3, 4, true),    // middle press
  ]
}

fn leaks(outputs: &[Event]) -> Vec<Event> {
  outputs
    .iter()
    .filter(|event| matches!(event, Event::Key(_)))
    .cloned()
    .collect()
}

fn assert_every_split_is_consumed_or_passed(stream: &[u8]) {
  let whole = read_projection(stream, &[]);
  assert!(
    matches!(whole.as_slice(), [Event::Mouse(_)]),
    "{stream:?} parses as one mouse event: {whole:?}"
  );
  assert_eq!(run_guard(whole.clone()), whole, "{stream:?} unsplit");
  let decoded = stream.starts_with(b"\x1b[<")
    && matches!(
      whole.as_slice(),
      [Event::Mouse(CtMouse {
        kind: CtMouseKind::ScrollUp
          | CtMouseKind::ScrollDown
          | CtMouseKind::Down(crossterm::event::MouseButton::Left)
          | CtMouseKind::Up(crossterm::event::MouseButton::Left)
          | CtMouseKind::Drag(crossterm::event::MouseButton::Left),
        ..
      })]
    );
  for split in 1..stream.len() {
    let events = read_projection(stream, &[split]);
    let outputs = run_guard(events.clone());
    let expected = if split == 1 && !decoded {
      Vec::new()
    } else {
      whole.clone()
    };
    assert_eq!(
      outputs, expected,
      "report {stream:?} split at {split}: {events:?} became {outputs:?}"
    );
  }
}

// -- the read-boundary defect and its repair ------------------------

fn read_projection(stream: &[u8], split_after: &[usize]) -> Vec<Event> {
  let mut ends: Vec<usize> = split_after
    .iter()
    .copied()
    .filter(|&e| e > 0 && e < stream.len())
    .collect();
  ends.sort_unstable();
  ends.dedup();
  ends.push(stream.len());

  let mut events = Vec::new();
  let mut buf: Vec<u8> = Vec::new();
  let mut start = 0;
  for &end in &ends {
    let chunk = &stream[start..end];
    start = end;
    for (idx, &b) in chunk.iter().enumerate() {
      let more = idx + 1 < chunk.len();
      buf.push(b);
      match model_parse(&buf, more) {
        ModelParse::Event(event) => {
          events.push(event);
          buf.clear();
        }
        ModelParse::Invalid => buf.clear(),
        ModelParse::More => {}
      }
    }
  }
  events
}

enum ModelParse {
  Event(Event),
  More,
  Invalid,
}

fn model_parse(buf: &[u8], more: bool) -> ModelParse {
  if buf[0] != 0x1b {
    if buf[0] >= 0x80 {
      return match std::str::from_utf8(buf) {
        Ok(text) => {
          let ch = text.chars().next().expect("non-empty");
          let modifiers = if ch.is_uppercase() {
            KeyModifiers::SHIFT
          } else {
            KeyModifiers::NONE
          };
          ModelParse::Event(Event::Key(KeyEvent::new(KeyCode::Char(ch), modifiers)))
        }
        Err(error) if error.error_len().is_none() => ModelParse::More,
        Err(_) => ModelParse::Invalid,
      };
    }
    // The control rows of `parse_event`, then
    // `char_code_to_event` (uppercase bytes carry SHIFT).
    return match buf[0] {
      b'\r' => ModelParse::Event(Event::Key(KeyCode::Enter.into())),
      b'\t' => ModelParse::Event(Event::Key(KeyCode::Tab.into())),
      0x7f => ModelParse::Event(Event::Key(KeyCode::Backspace.into())),
      c @ 0x01..=0x1a => ModelParse::Event(Event::Key(KeyEvent::new(
        KeyCode::Char((c - 0x1 + b'a') as char),
        KeyModifiers::CONTROL,
      ))),
      c @ 0x1c..=0x1f => ModelParse::Event(Event::Key(KeyEvent::new(
        KeyCode::Char((c - 0x1c + b'4') as char),
        KeyModifiers::CONTROL,
      ))),
      0x00 => ModelParse::Event(Event::Key(KeyEvent::new(
        KeyCode::Char(' '),
        KeyModifiers::CONTROL,
      ))),
      c => {
        let ch = char::from_u32(u32::from(c)).expect("ascii corpus");
        let modifiers = if ch.is_uppercase() {
          KeyModifiers::SHIFT
        } else {
          KeyModifiers::NONE
        };
        ModelParse::Event(Event::Key(KeyEvent::new(KeyCode::Char(ch), modifiers)))
      }
    };
  }
  if buf.len() == 1 {
    // The defect: a lone `ESC` at a partial-read tail commits.
    return if more {
      ModelParse::More
    } else {
      ModelParse::Event(Event::Key(KeyCode::Esc.into()))
    };
  }
  match buf[1] {
    0x1b => ModelParse::Event(Event::Key(KeyCode::Esc.into())),
    b'[' => {
      if buf.len() == 2 {
        return ModelParse::More;
      }
      let payload = &buf[2..];
      let last = *payload.last().expect("non-empty");
      if payload[0] == b'M' {
        // X10: `ESC [ M Cb Cx Cy`.
        if buf.len() < 6 {
          return ModelParse::More;
        }
        let kind = model_kind(buf[3].wrapping_sub(32), true).expect("corpus buttons");
        return ModelParse::Event(Event::Mouse(CtMouse {
          kind,
          column: u16::from(buf[4]) - 32 - 1,
          row: u16::from(buf[5]) - 32 - 1,
          modifiers: KeyModifiers::NONE,
        }));
      }
      if !(0x40..=0x7e).contains(&last) {
        return ModelParse::More;
      }
      if payload[0] == b'<' {
        if last != b'M' && last != b'm' {
          return ModelParse::More;
        }
        let Ok(text) = std::str::from_utf8(&payload[1..payload.len() - 1]) else {
          return ModelParse::Invalid;
        };
        let fields: Vec<&str> = text.split(';').collect();
        let (Ok(cb), Ok(x), Ok(y)) = (
          fields[0].parse::<u8>(),
          fields[1].parse::<u16>(),
          fields[2].parse::<u16>(),
        ) else {
          return ModelParse::Invalid;
        };
        let kind = model_kind(cb, last == b'M').expect("corpus buttons");
        let modifiers = model_modifiers(cb);
        return ModelParse::Event(Event::Mouse(CtMouse {
          kind,
          column: x - 1,
          row: y - 1,
          modifiers,
        }));
      }
      if payload[0] == b'[' {
        if buf.len() == 3 {
          return ModelParse::More;
        }
        return match last {
          val @ b'A'..=b'E' => ModelParse::Event(Event::Key(KeyCode::F(1 + val - b'A').into())),
          _ => ModelParse::Invalid,
        };
      }
      match last {
        b'A' => ModelParse::Event(Event::Key(KeyCode::Up.into())),
        b'B' => ModelParse::Event(Event::Key(KeyCode::Down.into())),
        b'C' => ModelParse::Event(Event::Key(KeyCode::Right.into())),
        b'D' => ModelParse::Event(Event::Key(KeyCode::Left.into())),
        // rxvt mouse (`parse_csi_rxvt_mouse`): `cb ; cx ; cy`
        // behind a digit-led CSI, `M` at the end.
        b'M' if payload[0].is_ascii_digit() => {
          let text = std::str::from_utf8(&payload[..payload.len() - 1]).expect("corpus is ascii");
          let mut fields = text.split(';');
          let cb = fields
            .next()
            .and_then(|field| field.parse::<u8>().ok())
            .and_then(|cb| cb.checked_sub(32))
            .expect("corpus buttons");
          let x: u16 = fields
            .next()
            .expect("corpus coordinates")
            .parse()
            .expect("corpus coordinates");
          let y: u16 = fields
            .next()
            .expect("corpus coordinates")
            .parse()
            .expect("corpus coordinates");
          let kind = model_kind(cb, true).expect("corpus buttons");
          ModelParse::Event(Event::Mouse(CtMouse {
            kind,
            column: x - 1,
            row: y - 1,
            modifiers: model_modifiers(cb),
          }))
        }
        b'u' => {
          let text = std::str::from_utf8(&payload[..payload.len() - 1]).expect("corpus is ascii");
          let mut fields = text.split(';');
          let codepoint: u32 = fields.next().expect("non-empty").parse().expect("corpus");
          let mut modifiers = KeyModifiers::empty();
          if let Some(mods) = fields.next() {
            let mask: u8 = mods
              .split(':')
              .next()
              .unwrap_or_default()
              .parse()
              .expect("corpus");
            modifiers = parse_modifiers(mask);
          }
          if (57399..=57426).contains(&codepoint) {
            let code = match codepoint {
              c @ 57399..=57408 => {
                KeyCode::Char(char::from_u32(c - 57399 + u32::from(b'0')).expect("digits"))
              }
              57409 => KeyCode::Char('.'),
              57410 => KeyCode::Char('/'),
              57411 => KeyCode::Char('*'),
              57412 => KeyCode::Char('-'),
              57413 => KeyCode::Char('+'),
              57414 => KeyCode::Enter,
              57415 => KeyCode::Char('='),
              57416 => KeyCode::Char(','),
              57417 => KeyCode::Left,
              57418 => KeyCode::Right,
              57419 => KeyCode::Up,
              57420 => KeyCode::Down,
              57421 => KeyCode::PageUp,
              57422 => KeyCode::PageDown,
              57423 => KeyCode::Home,
              57424 => KeyCode::End,
              57425 => KeyCode::Insert,
              57426 => KeyCode::Delete,
              _ => unreachable!("the keypad range is checked above"),
            };
            return ModelParse::Event(Event::Key(KeyEvent::new_with_kind_and_state(
              code,
              KeyModifiers::NONE,
              KeyEventKind::Press,
              KeyEventState::KEYPAD,
            )));
          }
          match codepoint {
            27 => ModelParse::Event(Event::Key(KeyEvent::new(KeyCode::Esc, modifiers))),
            13 => ModelParse::Event(Event::Key(KeyEvent::new(KeyCode::Enter, modifiers))),
            // The patched crossterm's `BARE_CSI_U` provenance: a
            // digits-only body is the bare printable form.
            c => ModelParse::Event(Event::Key(KeyEvent::new_with_kind_and_state(
              KeyCode::Char(char::from_u32(c).expect("corpus")),
              modifiers,
              KeyEventKind::Press,
              if text.bytes().all(|b| b.is_ascii_digit()) {
                KeyEventState::BARE_CSI_U
              } else {
                KeyEventState::empty()
              },
            ))),
          }
        }
        b'~' if payload == b"27;2;13~" => ModelParse::Event(Event::Key(KeyEvent::new(
          KeyCode::Enter,
          KeyModifiers::SHIFT,
        ))),
        b'~' if payload == b"200~" || payload == b"201~" => ModelParse::Invalid,
        _ => ModelParse::Invalid,
      }
    }
    _ => {
      let inner = &buf[1..];
      if inner[0] >= 0x80 {
        return match std::str::from_utf8(inner) {
          Ok(text) => {
            let ch = text.chars().next().expect("non-empty");
            let mut modifiers = KeyModifiers::ALT;
            if ch.is_uppercase() {
              modifiers |= KeyModifiers::SHIFT;
            }
            ModelParse::Event(Event::Key(KeyEvent::new(KeyCode::Char(ch), modifiers)))
          }
          Err(error) if error.error_len().is_none() => ModelParse::More,
          Err(_) => ModelParse::Invalid,
        };
      }
      let (code, modifiers) = match inner[0] {
        b'\r' => (KeyCode::Enter, KeyModifiers::ALT),
        b'\t' => (KeyCode::Tab, KeyModifiers::ALT),
        0x7f => (KeyCode::Backspace, KeyModifiers::ALT),
        c @ 0x01..=0x1a => (
          KeyCode::Char((c - 0x1 + b'a') as char),
          KeyModifiers::CONTROL | KeyModifiers::ALT,
        ),
        c @ 0x1c..=0x1f => (
          KeyCode::Char((c - 0x1c + b'4') as char),
          KeyModifiers::CONTROL | KeyModifiers::ALT,
        ),
        0x00 => (
          KeyCode::Char(' '),
          KeyModifiers::CONTROL | KeyModifiers::ALT,
        ),
        c => {
          let ch = char::from_u32(u32::from(c)).expect("ascii corpus");
          let mut modifiers = KeyModifiers::ALT;
          if ch.is_uppercase() {
            modifiers |= KeyModifiers::SHIFT;
          }
          (KeyCode::Char(ch), modifiers)
        }
      };
      ModelParse::Event(Event::Key(KeyEvent::new(code, modifiers)))
    }
  }
}

fn model_kind(cb: u8, press: bool) -> Option<CtMouseKind> {
  let button = (cb & 0b0000_0011) | ((cb & 0b1100_0000) >> 4);
  let dragging = cb & 0b0010_0000 != 0;
  let kind = match (button, dragging) {
    (0, false) => CtMouseKind::Down(MouseButton::Left),
    (1, false) => CtMouseKind::Down(MouseButton::Middle),
    (2, false) => CtMouseKind::Down(MouseButton::Right),
    (0, true) => CtMouseKind::Drag(MouseButton::Left),
    (1, true) => CtMouseKind::Drag(MouseButton::Middle),
    (2, true) => CtMouseKind::Drag(MouseButton::Right),
    (3, false) => CtMouseKind::Up(MouseButton::Left),
    (3..=5, true) => CtMouseKind::Moved,
    (4, false) => CtMouseKind::ScrollUp,
    (5, false) => CtMouseKind::ScrollDown,
    (6, false) => CtMouseKind::ScrollLeft,
    (7, false) => CtMouseKind::ScrollRight,
    _ => return None,
  };
  Some(match (kind, press) {
    (CtMouseKind::Down(button), false) => CtMouseKind::Up(button),
    (kind, _) => kind,
  })
}

fn model_modifiers(cb: u8) -> KeyModifiers {
  let mut modifiers = KeyModifiers::empty();
  if cb & 0b0000_0100 != 0 {
    modifiers |= KeyModifiers::SHIFT;
  }
  if cb & 0b0000_1000 != 0 {
    modifiers |= KeyModifiers::ALT;
  }
  if cb & 0b0001_0000 != 0 {
    modifiers |= KeyModifiers::CONTROL;
  }
  modifiers
}

#[test]
fn a_report_final_m_arriving_shifted_is_still_consumed() {
  let events = vec![
    esc_press(),
    char_press('['),
    char_press('<'),
    char_press('0'),
    char_press(';'),
    char_press('1'),
    char_press('3'),
    char_press(';'),
    char_press('2'),
    Event::Key(KeyEvent::new(KeyCode::Char('M'), KeyModifiers::SHIFT)),
  ];
  // The reassembled left press decodes to the press crossterm parses.
  assert_eq!(
    run_guard(events),
    read_projection(sgr(0, 13, 2, true).as_bytes(), &[])
  );
}

#[test]
fn the_committed_esc_split_never_leaks_a_report() {
  for report in report_corpus() {
    assert_every_split_is_consumed_or_passed(report.as_bytes());
  }
}

#[test]
fn a_drag_burst_with_one_bad_boundary_never_leaks() {
  let stream: String = [
    sgr(0, 13, 2, true),
    sgr(32, 14, 2, true),
    sgr(32, 15, 3, true),
    sgr(32, 16, 3, true),
    sgr(0, 16, 3, false),
  ]
  .concat();
  // The boundary lands after the drag report's `ESC`.
  let second_start = stream.find("\x1b[<32;14;2").expect("drag report in stream");
  let events = read_projection(stream.as_bytes(), &[second_start + 1]);
  let outputs = run_guard(events);
  let expected = read_projection(stream.as_bytes(), &[]);
  assert_eq!(expected.len(), 5, "one mouse event per report");
  assert_eq!(outputs, expected);
}

#[test]
fn a_report_split_across_three_reads_is_reassembled() {
  for (button, decoded) in [(32, true), (33, false)] {
    let report = sgr(button, 20, 5, true);
    let mid = report.find(';').expect("field separator");
    let events = read_projection(report.as_bytes(), &[1, mid, mid + 3]);
    let expected = if decoded {
      read_projection(report.as_bytes(), &[])
    } else {
      Vec::new()
    };
    assert_eq!(run_guard(events), expected);
  }
}

#[test]
fn a_split_wheel_report_decodes_to_the_scroll_event() {
  for report in [
    sgr(64, 20, 5, true),
    sgr(65, 1, 1, true),
    // Wheel up with shift and control; wheel down with alt, released.
    sgr(0b0101_0100, 120, 40, true),
    sgr(0b0100_1001, 7, 9, false),
  ] {
    let whole = read_projection(report.as_bytes(), &[]);
    assert!(
      matches!(
        whole.as_slice(),
        [Event::Mouse(CtMouse {
          kind: CtMouseKind::ScrollUp | CtMouseKind::ScrollDown,
          ..
        })]
      ),
      "{report:?} parses as a wheel event: {whole:?}"
    );
    let mid = report.find(';').expect("field separator");
    for splits in [vec![1], vec![1, mid], vec![1, mid, mid + 2]] {
      let events = read_projection(report.as_bytes(), &splits);
      assert_eq!(run_guard(events), whole, "{report:?} split at {splits:?}");
    }
  }
}

#[test]
fn a_split_wheel_report_keeps_the_stream_order() {
  let stream = format!("{}x", sgr(65, 3, 4, true));
  let events = read_projection(stream.as_bytes(), &[1]);
  assert_eq!(run_guard(events), read_projection(stream.as_bytes(), &[]));
}

// -- held Esc behavior ----------------------------------------------

#[test]
fn a_held_esc_flushes_as_the_key_press_at_the_deadline() {
  let mut guard = SequenceGuard::default();
  let now = Instant::now();
  assert_eq!(guard.feed(esc_press(), now).len(), 0);
  assert_eq!(
    guard
      .flush_expired((now + HOLD).checked_sub(Duration::from_millis(1)).unwrap())
      .len(),
    0
  );
  assert_eq!(guard.flush_expired(now + HOLD), vec![esc_press()]);
}

#[test]
fn esc_then_a_character_within_the_window_is_the_alt_combo() {
  // crossterm's single-read parse of `\x1ba`: alt+a.
  let mut guard = SequenceGuard::default();
  let now = Instant::now();
  assert_eq!(guard.feed(esc_press(), now).len(), 0);
  let mut expected = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE);
  expected.modifiers |= KeyModifiers::ALT;
  assert_eq!(
    guard.feed(char_press('a'), now + Duration::from_millis(1)),
    vec![Event::Key(expected)]
  );
}

#[test]
fn esc_then_an_unrelated_key_flushes_the_esc_first() {
  let mut guard = SequenceGuard::default();
  let now = Instant::now();
  assert_eq!(guard.feed(esc_press(), now).len(), 0);
  let left = Event::Key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
  assert_eq!(
    guard.feed(left.clone(), now + Duration::from_millis(1)),
    vec![esc_press(), left]
  );
}

#[test]
fn esc_then_a_parsed_mouse_event_flushes_the_esc_and_passes_the_event() {
  let mut guard = SequenceGuard::default();
  let now = Instant::now();
  assert_eq!(guard.feed(esc_press(), now).len(), 0);
  let wheel = Event::Mouse(CtMouse {
    kind: CtMouseKind::ScrollUp,
    column: 3,
    row: 4,
    modifiers: KeyModifiers::NONE,
  });
  assert_eq!(
    guard.feed(wheel.clone(), now + Duration::from_millis(1)),
    vec![esc_press(), wheel],
    "the held Esc flushes first, the event passes unchanged"
  );
}

#[test]
fn a_half_assembled_sequence_is_dropped_at_the_deadline_never_typed() {
  let mut guard = SequenceGuard::default();
  let now = Instant::now();
  assert_eq!(guard.feed(esc_press(), now).len(), 0);
  for (offset, c) in ['[', '<', '6', '4'].iter().enumerate() {
    assert_eq!(
      guard
        .feed(
          char_press(*c),
          now + Duration::from_millis(offset as u64 + 1)
        )
        .len(),
      0
    );
  }
  assert_eq!(
    guard
      .flush_expired(now + HOLD + Duration::from_millis(4))
      .len(),
    0
  );
}

#[test]
fn a_non_keyboard_event_flushes_the_held_esc_first() {
  let mut guard = SequenceGuard::default();
  let now = Instant::now();
  assert_eq!(guard.feed(esc_press(), now).len(), 0);
  let resize = Event::Resize(80, 24);
  let outputs = guard.feed(resize.clone(), now + Duration::from_millis(1));
  assert_eq!(outputs, vec![esc_press(), resize]);
}

#[test]
fn poll_deadline_parks_when_nothing_is_held() {
  let guard = SequenceGuard::default();
  assert_eq!(guard.poll_deadline(Instant::now()), None);
}

#[test]
fn poll_deadline_is_the_remaining_hold() {
  let mut guard = SequenceGuard::default();
  let now = Instant::now();
  assert_eq!(guard.feed(esc_press(), now).len(), 0);
  assert_eq!(
    guard.poll_deadline(now + Duration::from_millis(6)),
    Some(Duration::from_millis(4))
  );
  assert_eq!(guard.poll_deadline(now + HOLD), Some(Duration::ZERO));
}

// -- reassembled key sequences --------------------------------------

#[test]
fn a_split_arrow_key_arrives_as_the_key() {
  let outputs = run_guard(read_projection(b"\x1b[A", &[1]));
  assert_eq!(
    leaks(&outputs),
    vec![Event::Key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE))]
  );
}

#[test]
fn a_split_modified_nav_key_keeps_its_modifiers() {
  let outputs = run_guard(read_projection(b"\x1b[1;5A", &[1]));
  assert_eq!(
    leaks(&outputs),
    vec![Event::Key(KeyEvent::new(
      KeyCode::Up,
      KeyModifiers::CONTROL
    ))]
  );
}

#[test]
fn a_split_kitty_esc_press_stays_the_escape_key() {
  let outputs = run_guard(read_projection(b"\x1b[27u", &[1]));
  assert_eq!(leaks(&outputs), vec![esc_press()]);
}

#[test]
fn a_split_csi_u_printable_arrives_as_the_character() {
  let outputs = run_guard(read_projection(b"\x1b[97u", &[1]));
  assert_eq!(
    leaks(&outputs),
    vec![Event::Key(KeyEvent::new_with_kind_and_state(
      KeyCode::Char('a'),
      KeyModifiers::NONE,
      KeyEventKind::Press,
      KeyEventState::BARE_CSI_U,
    ))]
  );
}

#[test]
fn every_split_of_an_x10_mouse_report_is_consumed_or_passed() {
  // `ESC [ M Cb Cx Cy` with Cb=0x20 (left press), Cx=0x21, Cy=0x22.
  assert_every_split_is_consumed_or_passed(&[0x1b_u8, b'[', b'M', 0x20, 0x21, 0x22]);
}

#[test]
fn a_split_osc_reply_is_consumed_whole() {
  let outputs = run_guard(read_projection(b"\x1b]52;c;YWJj\x07", &[1]));
  assert_eq!(outputs, Vec::new());
}

#[test]
fn a_split_bracketed_paste_marker_is_consumed_and_the_text_flows() {
  let outputs = run_guard(read_projection(b"\x1b[200~hi", &[1]));
  assert_eq!(outputs, vec![char_press('h'), char_press('i')]);
}

#[test]
fn a_split_bracketed_paste_end_marker_is_consumed() {
  let outputs = run_guard(read_projection(b"\x1b[201~", &[1]));
  assert_eq!(leaks(&outputs).len(), 0);
}

// -- the review fixes: expiry, rxvt, keypad CSI-u, UTF-8 ALT ------

#[test]
fn an_expired_hold_flushes_the_esc_before_the_next_key() {
  let mut guard = SequenceGuard::default();
  let now = Instant::now();
  assert_eq!(guard.feed(esc_press(), now).len(), 0);
  assert_eq!(
    guard.feed(char_press('a'), now + HOLD + Duration::from_millis(1)),
    vec![esc_press(), char_press('a')]
  );
}

#[test]
fn an_expired_half_assembled_sequence_drops_and_the_key_types() {
  let mut guard = SequenceGuard::default();
  let now = Instant::now();
  assert_eq!(guard.feed(esc_press(), now).len(), 0);
  assert_eq!(
    guard
      .feed(char_press('['), now + Duration::from_millis(1))
      .len(),
    0
  );
  assert_eq!(
    guard.feed(char_press('x'), now + HOLD + Duration::from_millis(2)),
    vec![char_press('x')]
  );
}

#[test]
fn every_split_of_an_rxvt_report_is_consumed_or_passed() {
  assert_every_split_is_consumed_or_passed(b"\x1b[32;30;40;M");
  assert_every_split_is_consumed_or_passed(b"\x1b[64;30;40;M");
  // Malformed fields are consumed the same way.
  let outputs = run_guard(read_projection(b"\x1b[0;0;0M", &[1]));
  assert_eq!(outputs, Vec::new());
}

#[test]
fn a_split_keypad_csi_u_arrives_as_the_key() {
  let outputs = run_guard(read_projection(b"\x1b[57399u", &[1]));
  assert_eq!(
    leaks(&outputs),
    vec![Event::Key(KeyEvent::new_with_kind_and_state(
      KeyCode::Char('0'),
      KeyModifiers::NONE,
      KeyEventKind::Press,
      KeyEventState::KEYPAD,
    ))]
  );
  let outputs = run_guard(read_projection(b"\x1b[57414u", &[1]));
  assert_eq!(
    leaks(&outputs),
    vec![Event::Key(KeyEvent::new_with_kind_and_state(
      KeyCode::Enter,
      KeyModifiers::NONE,
      KeyEventKind::Press,
      KeyEventState::KEYPAD,
    ))]
  );
  // The rest of the functional range stays consumed (TS drops it
  // too, and no surface dispatches it).
  let outputs = run_guard(read_projection(b"\x1b[57427u", &[1]));
  assert_eq!(outputs, Vec::new());
}

#[test]
fn a_split_legacy_function_key_form_stays_ts_exact() {
  let outputs = run_guard(read_projection(b"\x1b[[A", &[1]));
  assert_eq!(
    outputs,
    vec![Event::Key(KeyEvent::new(
      KeyCode::Char('A'),
      KeyModifiers::SHIFT
    ))]
  );
}

#[test]
fn a_split_alt_modified_character_keeps_the_alt() {
  // Alt+é: `\x1b` then the two UTF-8 bytes of é.
  let outputs = run_guard(read_projection("\x1b\u{e9}".as_bytes(), &[1]));
  assert_eq!(
    leaks(&outputs),
    vec![Event::Key(KeyEvent::new(
      KeyCode::Char('\u{e9}'),
      KeyModifiers::ALT
    ))]
  );
  // Alt+É arrives SHIFT-modified (crossterm adds SHIFT to
  // uppercase characters).
  let outputs = run_guard(read_projection("\x1b\u{c9}".as_bytes(), &[1]));
  assert_eq!(
    leaks(&outputs),
    vec![Event::Key(KeyEvent::new(
      KeyCode::Char('\u{c9}'),
      KeyModifiers::ALT | KeyModifiers::SHIFT
    ))]
  );
}

#[test]
fn a_split_alt_ctrl_digit_reconstructs_the_combo() {
  let outputs = run_guard(read_projection(b"\x1b\x1c", &[1]));
  assert_eq!(
    leaks(&outputs),
    vec![Event::Key(KeyEvent::new(
      KeyCode::Char('4'),
      KeyModifiers::CONTROL | KeyModifiers::ALT
    ))]
  );
}

#[test]
fn a_split_kitty_shift_enter_arrives_as_the_shift_enter_key() {
  for split in [1usize, 2, 5, 8] {
    let events = read_projection(b"\x1b[13;2u", &[split]);
    let outputs = run_guard(events.clone());
    assert_eq!(
      leaks(&outputs),
      vec![Event::Key(KeyEvent::new(
        KeyCode::Enter,
        KeyModifiers::SHIFT
      ))],
      "split at {split}: {events:?} as {outputs:?}"
    );
  }
  let outputs = run_guard(vec![Event::Key(KeyEvent::new(
    KeyCode::Enter,
    KeyModifiers::SHIFT,
  ))]);
  assert_eq!(
    leaks(&outputs),
    vec![Event::Key(KeyEvent::new(
      KeyCode::Enter,
      KeyModifiers::SHIFT
    ))]
  );
}

#[test]
fn modify_other_keys_shift_enter_survives_every_read_boundary() {
  let input = b"a\x1b[27;2;13~b";
  for split in 0..=input.len() {
    let events = leaks(&run_guard(read_projection(input, &[split])));
    assert_eq!(
      events,
      vec![
        char_press('a'),
        Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT)),
        char_press('b'),
      ],
      "split at {split}"
    );
    let mut editor = crate::editor::Editor::new();
    for event in events {
      let Event::Key(key) = event else {
        unreachable!("key events asserted above");
      };
      editor.handle_input(&crate::keys::key_event_to_id(&key).expect("key id"));
    }
    assert_eq!(editor.get_lines(), vec!["a", "b"], "split at {split}");
    assert!(editor
      .take_events()
      .iter()
      .all(|event| !matches!(event, crate::editor::EditorEvent::Submitted(_))));
  }
}

#[test]
fn a_split_shift_enter_inserts_a_newline_in_the_editor() {
  let outputs = run_guard(read_projection(b"\x1b[13;2u", &[1]));
  let key = leaks(&outputs)
    .into_iter()
    .find_map(|event| match event {
      Event::Key(key) => Some(key),
      _ => None,
    })
    .expect("the shift+enter key");
  let id = crate::keys::key_event_to_id(&key).expect("the key id");
  assert_eq!(id, "shift+enter");
  let mut editor = crate::editor::Editor::new();
  editor.handle_input("a");
  editor.handle_input(&id);
  assert_eq!(editor.get_lines(), vec!["a", ""]);
  // The newline press carries only its Changed event -- a submit
  // never rides along.
  assert!(
    editor
      .take_events()
      .into_iter()
      .all(|event| !matches!(event, crate::editor::EditorEvent::Submitted(_))),
    "the newline press never submits"
  );
}
