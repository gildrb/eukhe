use std::sync::LazyLock;

use crate::wire::{Reader, WireError, Writer};
use crate::Entry;

#[must_use]
pub fn to256(rgb: [u8; 3]) -> u8 {
  ask(0, rgb, |r| {
    u8::try_from(r.u32()?).map_err(|_| WireError::malformed("an xterm-256 index"))
  })
}

#[must_use]
pub fn light(rgb: [u8; 3]) -> bool {
  ask(1, rgb, crate::wire::read_bool)
}

static PALETTE: LazyLock<[[u8; 3]; 256]> = LazyLock::new(|| {
  Entry::Color.evaluate(Writer::new().tag(2), |r| {
    r.array("the 256 colors of the palette", get_rgb)
  })
});

#[must_use]
pub fn ansi256(index: u8) -> [u8; 3] {
  PALETTE[usize::from(index)]
}

pub(crate) fn get_rgb(r: &mut Reader<'_>) -> Result<[u8; 3], WireError> {
  let mut channel = || {
    let c = r.u32()?;
    u8::try_from(c).map_err(|_| WireError::malformed("a channel of at most 255"))
  };
  Ok([channel()?, channel()?, channel()?])
}

fn ask<T>(
  tag: u32,
  [red, green, blue]: [u8; 3],
  item: impl FnOnce(&mut Reader<'_>) -> Result<T, WireError>,
) -> T {
  let mut w = Writer::new();
  w.tag(tag)
    .count(1)
    .u32(red.into())
    .u32(green.into())
    .u32(blue.into());
  Entry::Color.evaluate(&mut w, |r| {
    r.exact_count(1, "an answer per color")?;
    item(r)
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_core_answers() {
    assert_eq!(
      (to256([255, 0, 0]), light([255, 255, 255]), ansi256(1)),
      (196, true, [128, 0, 0])
    );
  }
}
