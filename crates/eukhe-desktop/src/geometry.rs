use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FramePoint {
  pub x: f64,
  pub y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GlobalPoint {
  pub x: f64,
  pub y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PixelSize {
  pub width: u32,
  pub height: u32,
}

impl PixelSize {
  pub(crate) fn rgba_len(self) -> Option<usize> {
    usize::try_from(u64::from(self.width) * u64::from(self.height) * 4).ok()
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalRect {
  pub x: i32,
  pub y: i32,
  pub width: u32,
  pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ElementBounds {
  pub x: f64,
  pub y: f64,
  pub width: f64,
  pub height: f64,
}

impl ElementBounds {
  #[must_use]
  pub fn center(&self) -> GlobalPoint {
    GlobalPoint {
      x: self.x + self.width / 2.0,
      y: self.y + self.height / 2.0,
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScrollDelta {
  pub dx: i32,
  pub dy: i32,
}
