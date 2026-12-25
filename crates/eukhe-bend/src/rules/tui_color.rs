use crate::wire::{Reader, WireError, Writer, NAT_MAX};
use crate::Entry;

pub const RAMP_MAX: usize = 255;

pub type Rgb = [u8; 3];

/// # Panics
#[must_use]
pub fn ramp(low: Rgb, high: Rgb, rungs: usize) -> Vec<Rgb> {
  let mut request = Writer::new();
  request.tag(0);
  for channel in low.into_iter().chain(high) {
    request.nat(u64::from(channel));
  }
  request.count(rungs);
  Entry::TuiColor.evaluate(&mut request, |reader| {
    reader.list(|reader| Ok([channel(reader)?, channel(reader)?, channel(reader)?]))
  })
}

fn channel(reader: &mut Reader<'_>) -> Result<u8, WireError> {
  let value = reader.tag_of(256, "a channel (0 to 255)")?;
  Ok(u8::try_from(value).expect("tag_of(256) answers a value below 256"))
}

#[must_use]
pub fn band(tokens: u64, window: u64) -> usize {
  let mut request = Writer::new();
  request
    .tag(1)
    .nat(tokens.min(NAT_MAX))
    .nat(window.min(NAT_MAX));
  Entry::TuiColor.evaluate(&mut request, |reader| {
    Ok(reader.tag_of(4, "a usage band (0 to 3)")? as usize)
  })
}

#[must_use]
pub fn roles() -> Vec<usize> {
  Entry::TuiColor.evaluate(Writer::new().tag(2), |reader| reader.list(Reader::count))
}

#[cfg(test)]
#[path = "tui_color_tests.rs"]
mod tests;
