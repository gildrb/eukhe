use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A modifier key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Modifier {
  Ctrl,
  Alt,
  Shift,
  /// Command on macOS, Super elsewhere.
  Meta,
}

impl Modifier {
  const ALL: [Self; 4] = [Self::Ctrl, Self::Alt, Self::Shift, Self::Meta];

  const fn bit(self) -> u8 {
    match self {
      Self::Ctrl => 1,
      Self::Alt => 2,
      Self::Shift => 4,
      Self::Meta => 8,
    }
  }

  const fn name(self) -> &'static str {
    match self {
      Self::Ctrl => "ctrl",
      Self::Alt => "alt",
      Self::Shift => "shift",
      Self::Meta => "meta",
    }
  }
}

/// A set of held modifiers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Modifiers(u8);

impl Modifiers {
  pub const NONE: Self = Self(0);

  #[must_use]
  pub const fn contains(self, modifier: Modifier) -> bool {
    self.0 & modifier.bit() != 0
  }

  #[must_use]
  pub const fn with(self, modifier: Modifier) -> Self {
    Self(self.0 | modifier.bit())
  }

  fn with_unique(self, modifier: Modifier) -> Result<Self, KeyError> {
    if self.contains(modifier) {
      Err(KeyError::DuplicateModifier { modifier })
    } else {
      Ok(self.with(modifier))
    }
  }

  /// The held modifiers in press order: ctrl, alt, shift, meta.
  pub fn iter(self) -> impl Iterator<Item = Modifier> {
    Modifier::ALL
      .into_iter()
      .filter(move |modifier| self.contains(*modifier))
  }
}

impl Serialize for Modifiers {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(self.iter())
  }
}

impl<'de> Deserialize<'de> for Modifiers {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let list = Vec::<Modifier>::deserialize(deserializer)?;
    list.into_iter().try_fold(Self::NONE, |held, modifier| {
      held.with_unique(modifier).map_err(serde::de::Error::custom)
    })
  }
}

/// A function key, F1 through F24.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FunctionKey(u8);

impl FunctionKey {
  #[must_use]
  pub const fn number(self) -> u8 {
    self.0
  }
}

/// A key that is not a modifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
  Enter,
  Escape,
  Tab,
  Space,
  Backspace,
  Delete,
  Insert,
  Home,
  End,
  PageUp,
  PageDown,
  Up,
  Down,
  Left,
  Right,
  CapsLock,
  NumLock,
  PrintScreen,
  Function(FunctionKey),
  /// The key that types this character, lowercased.
  Char(char),
}

/// A chord component: a modifier or a key.
#[derive(Clone, Copy)]
enum Part {
  Modifier(Modifier),
  Key(Key),
}

/// Names a chord component takes, ignoring ASCII case.
const NAMES: &[(&str, Part)] = &[
  ("ctrl", Part::Modifier(Modifier::Ctrl)),
  ("control", Part::Modifier(Modifier::Ctrl)),
  ("shift", Part::Modifier(Modifier::Shift)),
  ("alt", Part::Modifier(Modifier::Alt)),
  ("option", Part::Modifier(Modifier::Alt)),
  ("meta", Part::Modifier(Modifier::Meta)),
  ("cmd", Part::Modifier(Modifier::Meta)),
  ("command", Part::Modifier(Modifier::Meta)),
  ("super", Part::Modifier(Modifier::Meta)),
  ("win", Part::Modifier(Modifier::Meta)),
  ("windows", Part::Modifier(Modifier::Meta)),
  ("enter", Part::Key(Key::Enter)),
  ("return", Part::Key(Key::Enter)),
  ("esc", Part::Key(Key::Escape)),
  ("escape", Part::Key(Key::Escape)),
  ("tab", Part::Key(Key::Tab)),
  ("space", Part::Key(Key::Space)),
  ("backspace", Part::Key(Key::Backspace)),
  ("delete", Part::Key(Key::Delete)),
  ("del", Part::Key(Key::Delete)),
  ("insert", Part::Key(Key::Insert)),
  ("home", Part::Key(Key::Home)),
  ("end", Part::Key(Key::End)),
  ("pageup", Part::Key(Key::PageUp)),
  ("pagedown", Part::Key(Key::PageDown)),
  ("up", Part::Key(Key::Up)),
  ("arrowup", Part::Key(Key::Up)),
  ("down", Part::Key(Key::Down)),
  ("arrowdown", Part::Key(Key::Down)),
  ("left", Part::Key(Key::Left)),
  ("arrowleft", Part::Key(Key::Left)),
  ("right", Part::Key(Key::Right)),
  ("arrowright", Part::Key(Key::Right)),
  ("capslock", Part::Key(Key::CapsLock)),
  ("numlock", Part::Key(Key::NumLock)),
  ("printscreen", Part::Key(Key::PrintScreen)),
  ("printscr", Part::Key(Key::PrintScreen)),
];

fn part(name: &str) -> Result<Part, KeyError> {
  if let Some((_, part)) = NAMES
    .iter()
    .find(|(known, _)| known.eq_ignore_ascii_case(name))
  {
    return Ok(*part);
  }
  if let Some(key) = function_key(name) {
    return Ok(Part::Key(Key::Function(key)));
  }
  let mut chars = name.chars();
  if let (Some(character), None) = (chars.next(), chars.next()) {
    Ok(Part::Key(Key::Char(
      character.to_lowercase().next().unwrap_or(character),
    )))
  } else {
    Err(KeyError::Unknown {
      name: name.to_owned(),
    })
  }
}

fn function_key(name: &str) -> Option<FunctionKey> {
  let number = name
    .strip_prefix('f')
    .or_else(|| name.strip_prefix('F'))?
    .parse::<u8>()
    .ok()?;
  (1..=24).contains(&number).then_some(FunctionKey(number))
}

/// Modifiers held while one key is pressed, or the modifiers alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Chord {
  pub modifiers: Modifiers,
  /// `None`: the chord presses and releases its modifiers alone.
  pub key: Option<Key>,
}

impl FromStr for Chord {
  type Err = KeyError;

  /// Parses `cmd+shift+p`: `+`-separated names, at most one non-modifier.
  fn from_str(chord: &str) -> Result<Self, KeyError> {
    chord.split('+').map(str::trim).try_fold(
      Self {
        modifiers: Modifiers::NONE,
        key: None,
      },
      |held, name| {
        if name.is_empty() {
          return Err(KeyError::Empty {
            chord: chord.to_owned(),
          });
        }
        held.add(part(name)?)
      },
    )
  }
}

impl Chord {
  fn add(self, part: Part) -> Result<Self, KeyError> {
    match (part, self.key) {
      (Part::Modifier(modifier), key) => Ok(Self {
        modifiers: self.modifiers.with_unique(modifier)?,
        key,
      }),
      (Part::Key(key), None) => Ok(Self {
        modifiers: self.modifiers,
        key: Some(key),
      }),
      (Part::Key(second), Some(first)) => Err(KeyError::TwoKeys {
        first: KeyName(first).to_string(),
        second: KeyName(second).to_string(),
      }),
    }
  }
}

struct KeyName(Key);

impl fmt::Display for KeyName {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self.0 {
      Key::Enter => f.write_str("enter"),
      Key::Escape => f.write_str("escape"),
      Key::Tab => f.write_str("tab"),
      Key::Space => f.write_str("space"),
      Key::Backspace => f.write_str("backspace"),
      Key::Delete => f.write_str("delete"),
      Key::Insert => f.write_str("insert"),
      Key::Home => f.write_str("home"),
      Key::End => f.write_str("end"),
      Key::PageUp => f.write_str("pageup"),
      Key::PageDown => f.write_str("pagedown"),
      Key::Up => f.write_str("up"),
      Key::Down => f.write_str("down"),
      Key::Left => f.write_str("left"),
      Key::Right => f.write_str("right"),
      Key::CapsLock => f.write_str("capslock"),
      Key::NumLock => f.write_str("numlock"),
      Key::PrintScreen => f.write_str("printscreen"),
      Key::Function(key) => write!(f, "f{}", key.number()),
      Key::Char(character) => write!(f, "{character}"),
    }
  }
}

impl fmt::Display for Chord {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let mut first = true;
    for modifier in self.modifiers.iter() {
      if !first {
        f.write_str("+")?;
      }
      f.write_str(modifier.name())?;
      first = false;
    }
    if let Some(key) = self.key {
      if !first {
        f.write_str("+")?;
      }
      KeyName(key).fmt(f)?;
    }
    Ok(())
  }
}

impl Serialize for Chord {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(self)
  }
}

impl<'de> Deserialize<'de> for Chord {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    Cow::<'de, str>::deserialize(deserializer)?
      .parse()
      .map_err(serde::de::Error::custom)
  }
}

/// Why a chord did not parse.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum KeyError {
  #[error("chord {chord:?} has an empty component; nothing was sent")]
  Empty { chord: String },
  #[error("unknown key {name:?}; nothing was sent")]
  Unknown { name: String },
  #[error("modifier {} appears twice; nothing was sent", .modifier.name())]
  DuplicateModifier { modifier: Modifier },
  #[error("a chord presses one key with its modifiers, not {first} and {second}; send one key step per key; nothing was sent")]
  TwoKeys { first: String, second: String },
}

#[cfg(test)]
#[path = "keys_tests.rs"]
mod tests;
