//! A helper pane's terminal host: a small process launched in a Rex pane
//! that hands its terminal to the Eukhe Rex UI over a Unix socket. It
//! writes the frames the UI sends and forwards key and paste events back.

use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::Mutex;

use base64::Engine as _;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use serde_json::{json, Value};

/// The helper's entry point; returns the process exit code.
pub fn run(sock: &str, token: &str) -> i32 {
  let Ok(stream) = UnixStream::connect(sock) else {
    return 1;
  };
  if crossterm::terminal::enable_raw_mode().is_err() {
    return 1;
  }
  let mut out = io::stdout();
  if out
    .write_all(b"\x1b[?1049h\x1b[?25l\x1b[?2004h\x1b[>7u")
    .and_then(|()| out.flush())
    .is_err()
  {
    restore();
    return 1;
  }
  let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
  let Ok(writer_stream) = stream.try_clone() else {
    restore();
    return 1;
  };
  let writer = std::sync::Arc::new(Mutex::new(writer_stream));
  let hello = json!({
    "type": "hello",
    "id": token,
    "cols": cols,
    "rows": rows,
  });
  if send_line(&writer, &hello).is_err() {
    restore();
    return 1;
  }

  let reader_stream = stream;
  std::thread::spawn(move || {
    let mut reader = BufReader::new(reader_stream);
    let mut line = String::new();
    loop {
      line.clear();
      match reader.read_line(&mut line) {
        Ok(0) | Err(_) => break,
        Ok(_) => {}
      }
      let Ok(message) = serde_json::from_str::<Value>(&line) else {
        continue;
      };
      if message.get("type").and_then(Value::as_str) != Some("frame") {
        continue;
      }
      let Some(data) = message.get("data").and_then(Value::as_str) else {
        continue;
      };
      let Ok(frame) = base64::engine::general_purpose::STANDARD.decode(data) else {
        continue;
      };
      let mut stdout = io::stdout();
      if stdout
        .write_all(&frame)
        .and_then(|()| stdout.flush())
        .is_err()
      {
        break;
      }
    }
    restore();
    std::process::exit(0);
  });

  loop {
    let event = match crossterm::event::poll(std::time::Duration::from_millis(100)) {
      Ok(true) => match crossterm::event::read() {
        Ok(event) => event,
        Err(_) => break,
      },
      Ok(false) => continue,
      Err(_) => break,
    };
    match event {
      Event::Key(key) if key.kind != KeyEventKind::Release => {
        let Some(code) = encode_code(key.code) else {
          continue;
        };
        let message = json!({
          "type": "input",
          "code": code,
          "mods": modifier_bits(key.modifiers),
        });
        if send_line(&writer, &message).is_err() {
          break;
        }
      }
      Event::Paste(text) => {
        if send_line(&writer, &json!({"type": "paste", "text": text})).is_err() {
          break;
        }
      }
      Event::Resize(cols, rows)
        if send_line(
          &writer,
          &json!({"type": "resize", "cols": cols, "rows": rows}),
        )
        .is_err() =>
      {
        break;
      }
      _ => {}
    }
  }
  restore();
  0
}

fn send_line(writer: &Mutex<UnixStream>, message: &Value) -> io::Result<()> {
  let mut line = serde_json::to_string(message)
    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
  line.push('\n');
  let mut stream = writer
    .lock()
    .map_err(|_| io::Error::other("socket lock poisoned"))?;
  stream.write_all(line.as_bytes())?;
  stream.flush()
}

fn restore() {
  let mut out = io::stdout();
  let _ = out.write_all(b"\x1b[0m\x1b[?2004l\x1b[<u\x1b[?25h\x1b[?1049l");
  let _ = out.flush();
  let _ = crossterm::terminal::disable_raw_mode();
}

fn modifier_bits(modifiers: KeyModifiers) -> u8 {
  let mut bits = 0;
  if modifiers.contains(KeyModifiers::SHIFT) {
    bits |= 1;
  }
  if modifiers.contains(KeyModifiers::CONTROL) {
    bits |= 2;
  }
  if modifiers.contains(KeyModifiers::ALT) {
    bits |= 4;
  }
  if modifiers.contains(KeyModifiers::SUPER) {
    bits |= 8;
  }
  if modifiers.contains(KeyModifiers::HYPER) {
    bits |= 16;
  }
  if modifiers.contains(KeyModifiers::META) {
    bits |= 32;
  }
  bits
}

fn modifiers_from_bits(bits: u8) -> KeyModifiers {
  let mut modifiers = KeyModifiers::empty();
  if bits & 1 != 0 {
    modifiers |= KeyModifiers::SHIFT;
  }
  if bits & 2 != 0 {
    modifiers |= KeyModifiers::CONTROL;
  }
  if bits & 4 != 0 {
    modifiers |= KeyModifiers::ALT;
  }
  if bits & 8 != 0 {
    modifiers |= KeyModifiers::SUPER;
  }
  if bits & 16 != 0 {
    modifiers |= KeyModifiers::HYPER;
  }
  if bits & 32 != 0 {
    modifiers |= KeyModifiers::META;
  }
  modifiers
}

fn encode_code(code: KeyCode) -> Option<Value> {
  Some(match code {
    KeyCode::Char(c) => json!({"char": c.to_string()}),
    KeyCode::Enter => json!("enter"),
    KeyCode::Tab => json!("tab"),
    KeyCode::BackTab => json!("backtab"),
    KeyCode::Backspace => json!("backspace"),
    KeyCode::Esc => json!("escape"),
    KeyCode::Left => json!("left"),
    KeyCode::Right => json!("right"),
    KeyCode::Up => json!("up"),
    KeyCode::Down => json!("down"),
    KeyCode::Home => json!("home"),
    KeyCode::End => json!("end"),
    KeyCode::PageUp => json!("pageup"),
    KeyCode::PageDown => json!("pagedown"),
    KeyCode::Insert => json!("insert"),
    KeyCode::Delete => json!("delete"),
    KeyCode::F(number) => json!({"f": number}),
    _ => return None,
  })
}

fn decode_code(value: &Value) -> Option<KeyCode> {
  match value {
    Value::String(name) => Some(match name.as_str() {
      "enter" => KeyCode::Enter,
      "tab" => KeyCode::Tab,
      "backtab" => KeyCode::BackTab,
      "backspace" => KeyCode::Backspace,
      "escape" => KeyCode::Esc,
      "left" => KeyCode::Left,
      "right" => KeyCode::Right,
      "up" => KeyCode::Up,
      "down" => KeyCode::Down,
      "home" => KeyCode::Home,
      "end" => KeyCode::End,
      "pageup" => KeyCode::PageUp,
      "pagedown" => KeyCode::PageDown,
      "insert" => KeyCode::Insert,
      "delete" => KeyCode::Delete,
      _ => return None,
    }),
    Value::Object(object) => {
      if let Some(text) = object.get("char").and_then(Value::as_str) {
        return text.chars().next().map(KeyCode::Char);
      }
      object
        .get("f")
        .and_then(Value::as_u64)
        .map(|number| KeyCode::F(number as u8))
    }
    _ => None,
  }
}

/// Decode one helper input message into a key or paste event.
pub fn decode_input(message: &Value) -> Option<crate::interactive::UiInput> {
  match message.get("type").and_then(Value::as_str)? {
    "input" => {
      let code = decode_code(message.get("code")?)?;
      let modifiers = modifiers_from_bits(message.get("mods").and_then(Value::as_u64)? as u8);
      Some(crate::interactive::UiInput::Key(KeyEvent::new(
        code, modifiers,
      )))
    }
    "paste" => {
      let text = message.get("text").and_then(Value::as_str)?.to_string();
      Some(crate::interactive::UiInput::Paste(text))
    }
    _ => None,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn key_codes_round_trip() {
    for code in [
      KeyCode::Char('a'),
      KeyCode::Enter,
      KeyCode::Tab,
      KeyCode::BackTab,
      KeyCode::Backspace,
      KeyCode::Esc,
      KeyCode::Left,
      KeyCode::Right,
      KeyCode::Up,
      KeyCode::Down,
      KeyCode::Home,
      KeyCode::End,
      KeyCode::PageUp,
      KeyCode::PageDown,
      KeyCode::Insert,
      KeyCode::Delete,
      KeyCode::F(12),
    ] {
      let encoded = encode_code(code).expect("supported key code");
      assert_eq!(decode_code(&encoded), Some(code));
    }
    assert_eq!(decode_code(&json!({"f": 99})), Some(KeyCode::F(99)));
  }

  #[test]
  fn modifiers_round_trip() {
    for bits in [0u8, 1, 2, 4, 8, 16, 32, 63] {
      assert_eq!(modifier_bits(modifiers_from_bits(bits)), bits);
    }
  }

  #[test]
  fn input_messages_decode_to_keys_and_pastes() {
    let key = json!({"type": "input", "code": {"char": "x"}, "mods": 2});
    match decode_input(&key) {
      Some(crate::interactive::UiInput::Key(event)) => {
        assert_eq!(event.code, KeyCode::Char('x'));
        assert!(event.modifiers.contains(KeyModifiers::CONTROL));
      }
      _ => panic!("expected a key event"),
    }
    let paste = json!({"type": "paste", "text": "hello"});
    match decode_input(&paste) {
      Some(crate::interactive::UiInput::Paste(text)) => assert_eq!(text, "hello"),
      _ => panic!("expected a paste event"),
    }
  }
}
