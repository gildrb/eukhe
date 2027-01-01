use std::fmt;
use std::ops::{BitOr, BitOrAssign};

use crate::preferences::theme::Color;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Modifier(u8);

impl Modifier {
  pub const BOLD: Self = Self(1);
  pub const DIM: Self = Self(1 << 1);
  pub const ITALIC: Self = Self(1 << 2);
  pub const UNDERLINED: Self = Self(1 << 3);
  pub const REVERSED: Self = Self(1 << 4);
  pub const CROSSED_OUT: Self = Self(1 << 5);
  pub(crate) const IMAGE: Self = Self(1 << 6);
  pub(crate) const IMAGE_START: Self = Self(1 << 7);

  const NAMES: [(Self, &'static str); 6] = [
    (Self::BOLD, "bold"),
    (Self::DIM, "dim"),
    (Self::ITALIC, "italic"),
    (Self::UNDERLINED, "underlined"),
    (Self::REVERSED, "reversed"),
    (Self::CROSSED_OUT, "crossed_out"),
  ];

  #[must_use]
  pub const fn empty() -> Self {
    Self(0)
  }

  #[must_use]
  pub const fn is_empty(self) -> bool {
    self.0 == 0
  }

  #[must_use]
  pub const fn contains(self, other: Self) -> bool {
    self.0 & other.0 == other.0
  }
}

impl BitOr for Modifier {
  type Output = Self;

  fn bitor(self, rhs: Self) -> Self {
    Self(self.0 | rhs.0)
  }
}

impl BitOrAssign for Modifier {
  fn bitor_assign(&mut self, rhs: Self) {
    self.0 |= rhs.0;
  }
}

impl fmt::Debug for Modifier {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let mut set = f.debug_set();
    for (modifier, name) in Self::NAMES {
      if self.contains(modifier) {
        set.entry(&format_args!("{name}"));
      }
    }
    set.finish()
  }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Style {
  pub fg: Option<Color>,
  pub bg: Option<Color>,
  pub add_modifier: Modifier,
}

impl Style {
  #[must_use]
  pub const fn new() -> Self {
    Self {
      fg: None,
      bg: None,
      add_modifier: Modifier::empty(),
    }
  }

  #[must_use]
  pub const fn fg(mut self, color: Color) -> Self {
    self.fg = Some(color);
    self
  }

  #[must_use]
  pub const fn bg(mut self, color: Color) -> Self {
    self.bg = Some(color);
    self
  }

  #[must_use]
  pub const fn add_modifier(mut self, modifier: Modifier) -> Self {
    self.add_modifier = Modifier(self.add_modifier.0 | modifier.0);
    self
  }

  #[must_use]
  pub const fn patch(self, other: Self) -> Self {
    Self {
      fg: if let Some(color) = other.fg {
        Some(color)
      } else {
        self.fg
      },
      bg: if let Some(color) = other.bg {
        Some(color)
      } else {
        self.bg
      },
      add_modifier: Modifier(self.add_modifier.0 | other.add_modifier.0),
    }
  }
}

impl fmt::Debug for Style {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str("Style::new()")?;
    if let Some(fg) = self.fg {
      write!(f, ".fg(Color::{fg:?})")?;
    }
    if let Some(bg) = self.bg {
      write!(f, ".bg(Color::{bg:?})")?;
    }
    for (modifier, name) in Modifier::NAMES {
      if self.add_modifier.contains(modifier) {
        write!(f, ".{name}()")?;
      }
    }
    Ok(())
  }
}

#[cfg(test)]
mod tests;
