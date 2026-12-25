use crate::keys::{Chord, Key, Modifier};

/// One key transition with the modifier flags held during it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Press {
  pub(super) code: u16,
  pub(super) edge: Edge,
  pub(super) flags: u64,
  /// The text the key types, when it types any.
  pub(super) text: Option<char>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Edge {
  Down,
  Up,
}

const RETURN: u16 = 36;
const TAB: u16 = 48;
/// The key whose code carries Unicode text it does not itself type.
const UNICODE_CARRIER: u16 = 0;

/// Map each modifier to its virtual key code and `kCGEventFlagMask*` flag.
const fn modifier_mapping(modifier: Modifier) -> (u16, u64) {
  match modifier {
    Modifier::Ctrl => (59, 0x0004_0000),
    Modifier::Alt => (58, 0x0008_0000),
    Modifier::Shift => (56, 0x0002_0000),
    Modifier::Meta => (55, 0x0010_0000),
  }
}

/// Virtual codes of F1 through F20.
const FUNCTION_CODES: [u16; 20] = [
  122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79, 80, 90,
];

/// The ANSI keys that type these characters unshifted.
const CHAR_CODES: &[(char, u16)] = &[
  ('a', 0),
  ('s', 1),
  ('d', 2),
  ('f', 3),
  ('h', 4),
  ('g', 5),
  ('z', 6),
  ('x', 7),
  ('c', 8),
  ('v', 9),
  ('b', 11),
  ('q', 12),
  ('w', 13),
  ('e', 14),
  ('r', 15),
  ('y', 16),
  ('t', 17),
  ('1', 18),
  ('2', 19),
  ('3', 20),
  ('4', 21),
  ('6', 22),
  ('5', 23),
  ('=', 24),
  ('9', 25),
  ('7', 26),
  ('-', 27),
  ('8', 28),
  ('0', 29),
  (']', 30),
  ('o', 31),
  ('u', 32),
  ('[', 33),
  ('i', 34),
  ('p', 35),
  ('l', 37),
  ('j', 38),
  ('\'', 39),
  ('k', 40),
  (';', 41),
  ('\\', 42),
  (',', 43),
  ('/', 44),
  ('n', 45),
  ('m', 46),
  ('.', 47),
  ('`', 50),
];

/// A chord key's virtual code and the text it carries; `None` for a key
/// macOS keyboards lack (F21 to F24).
fn key_code(key: Key) -> Option<(u16, Option<char>)> {
  let code = match key {
    Key::Enter => RETURN,
    Key::Escape => 53,
    Key::Tab => TAB,
    Key::Space => return Some((49, Some(' '))),
    Key::Backspace => 51,
    Key::Delete => 117,
    Key::Insert => 114,
    Key::Home => 115,
    Key::End => 119,
    Key::PageUp => 116,
    Key::PageDown => 121,
    Key::Up => 126,
    Key::Down => 125,
    Key::Left => 123,
    Key::Right => 124,
    Key::CapsLock => 57,
    Key::NumLock => 71,
    Key::PrintScreen => 105,
    Key::Function(function) => {
      return FUNCTION_CODES
        .get(usize::from(function.number()).checked_sub(1)?)
        .map(|code| (*code, None));
    }
    Key::Char(character) => {
      let code = CHAR_CODES
        .iter()
        .find(|(typed, _)| *typed == character)
        .map_or(UNICODE_CARRIER, |(_, code)| *code);
      return Some((code, Some(character)));
    }
  };
  Some((code, None))
}

/// Why a chord has no macOS keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct NoKey;

/// The presses of `chord`: modifiers down in order, the key down and up,
/// then the modifiers up in reverse.
pub(super) fn chord_presses(chord: Chord) -> Result<Vec<Press>, NoKey> {
  let key = chord
    .key
    .map(key_code)
    .map(|code| code.ok_or(NoKey))
    .transpose()?;
  let modifier_count = chord.modifiers.iter().count();
  let mut presses = Vec::with_capacity(modifier_count * 2 + 2);
  let mut flags = 0;
  for modifier in chord.modifiers.iter() {
    let (code, modifier_flag) = modifier_mapping(modifier);
    flags |= modifier_flag;
    presses.push(Press {
      code,
      edge: Edge::Down,
      flags,
      text: None,
    });
  }
  if let Some((code, text)) = key {
    for edge in [Edge::Down, Edge::Up] {
      presses.push(Press {
        code,
        edge,
        flags,
        text,
      });
    }
  }
  for index in (0..modifier_count).rev() {
    let code = presses[index].code;
    // Before modifier `index` was pressed, its flags were those of the previous press (or zero),
    // and no other keys appear in that prefix.
    let flags = index
      .checked_sub(1)
      .map_or(0, |previous| presses[previous].flags);
    presses.push(Press {
      code,
      edge: Edge::Up,
      flags,
      text: None,
    });
  }
  Ok(presses)
}

/// The presses that type `text`: each character's Unicode text on virtual
/// key 0, line breaks and tabs as their own keys, which web content reads
/// by code.
pub(super) fn text_presses(text: &str) -> Vec<Press> {
  let mut presses = Vec::with_capacity(text.len() * 2);
  let mut characters = text.chars().peekable();
  while let Some(character) = characters.next() {
    let (code, typed) = match character {
      '\r' => {
        characters.next_if_eq(&'\n');
        (RETURN, None)
      }
      '\n' => (RETURN, None),
      '\t' => (TAB, None),
      _ => (UNICODE_CARRIER, Some(character)),
    };
    for edge in [Edge::Down, Edge::Up] {
      presses.push(Press {
        code,
        edge,
        flags: 0,
        text: typed,
      });
    }
  }
  presses
}

#[cfg(test)]
#[path = "keymap_tests.rs"]
mod tests;
