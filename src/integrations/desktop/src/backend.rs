use serde::{Deserialize, Serialize};

use crate::control::intervention::InputWatch;
use crate::control::{Sent, Token};
use crate::error::Error;
use crate::geometry::{GlobalPoint, ScrollDelta};
use crate::keys::{Chord, Modifiers};
use crate::text_range::Utf16Range;
use crate::types::{DeliveryMode, Focus, MenuPress};

pub(crate) use crate::ax::FieldKind;

#[allow(
  dead_code,
  reason = "the platform backends read the mode and menu policy"
)]
pub(crate) struct Delivery<'a> {
  pub(crate) mode: DeliveryMode,
  pub(crate) menus: MenuPress,
  token: &'a Token,
  watch: &'a InputWatch,
}

#[allow(dead_code, reason = "called by the platform backends")]
impl<'a> Delivery<'a> {
  pub(crate) fn new(
    mode: DeliveryMode,
    menus: MenuPress,
    token: &'a Token,
    watch: &'a InputWatch,
  ) -> Self {
    Self {
      mode,
      menus,
      token,
      watch,
    }
  }

  pub(crate) fn before_press(&self, sent: Sent) -> Result<(), Error> {
    self.token.check_sent(sent)?;
    self.watch.check_press(sent)
  }

  pub(crate) fn token(&self) -> &Token {
    self.token
  }

  pub(crate) fn watch(&self) -> &InputWatch {
    self.watch
  }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
  #[default]
  Left,
  Right,
  Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub struct ClickCount(u8);

impl ClickCount {
  pub const SINGLE: Self = Self(1);

  #[must_use]
  pub const fn get(self) -> u8 {
    self.0
  }
}

impl Default for ClickCount {
  fn default() -> Self {
    Self::SINGLE
  }
}

impl TryFrom<u8> for ClickCount {
  type Error = ClickCountRange;

  fn try_from(count: u8) -> Result<Self, ClickCountRange> {
    (1..=3)
      .contains(&count)
      .then_some(Self(count))
      .ok_or(ClickCountRange(count))
  }
}

impl From<ClickCount> for u8 {
  fn from(count: ClickCount) -> Self {
    count.0
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("click count {0} is outside 1 to 3")]
pub struct ClickCountRange(u8);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PointerEvent {
  Click {
    at: GlobalPoint,
    button: MouseButton,
    count: ClickCount,
    modifiers: Modifiers,
  },
  Scroll {
    at: GlobalPoint,
    delta: ScrollDelta,
  },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Typing<'a> {
  Text(&'a str),
  Chord(Chord),
}

pub(crate) struct ValueReadback {
  pub(crate) actual: Option<String>,
  pub(crate) field: FieldKind,
}

pub(crate) struct SelectionReadback {
  pub(crate) range: Utf16Range,
  pub(crate) value: String,
  pub(crate) focus: Focus,
}
