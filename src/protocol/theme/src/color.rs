use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Rgb {
  pub r: u8,
  pub g: u8,
  pub b: u8,
}

impl Rgb {
  #[must_use]
  pub const fn new(r: u8, g: u8, b: u8) -> Self {
    Self { r, g, b }
  }

  #[must_use]
  pub const fn from_channels([r, g, b]: [u8; 3]) -> Self {
    Self { r, g, b }
  }

  #[must_use]
  pub const fn channels(self) -> [u8; 3] {
    [self.r, self.g, self.b]
  }

  #[must_use]
  pub fn scaled(self, factor: f64) -> Self {
    // The clamp keeps the value in 0..=255, so the cast is exact.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let channel = |c: u8| (f64::from(c) * factor).round().clamp(0.0, 255.0) as u8;
    Self::new(channel(self.r), channel(self.g), channel(self.b))
  }
}

impl fmt::Display for Rgb {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(formatter, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
  Dark,
  Light,
}

#[must_use]
pub fn is_terminal_defined(index: u8) -> bool {
  index < 16
}
