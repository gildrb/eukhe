use crate::wire::{Reader, WireError, Writer, NAT_MAX};
use crate::Entry;

/// The most rungs a ramp takes: the entry refuses a longer one (no ramp
/// of more rungs has distinct colors: a channel spans at most 255).
pub const RAMP_MAX: usize = 255;

/// A color as its red, green and blue channels.
pub type Rgb = [u8; 3];

/// The `rungs` rungs of the effort ramp from `low` to `high`, lowest
/// first (`TC.ramp`): rung `rungs` is `high`.
///
/// # Panics
///
/// When `rungs` is above [`RAMP_MAX`] (the entry refuses it): callers
/// pass a model's effort ladder, a few levels of the level vocabulary.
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

/// One channel of a reply: a Nat below 256 (read as a tag of 256 values,
/// so a larger one is malformed at its offset).
fn channel(reader: &mut Reader<'_>) -> Result<u8, WireError> {
  let value = reader.tag_of(256, "a channel (0 to 255)")?;
  Ok(u8::try_from(value).expect("tag_of(256) answers a value below 256"))
}

/// The usage band of `tokens` in a `window`-token context (`TC.band`): how
/// many of the shares 1/2, 7/10 and 9/10 of the window the tokens reach; an
/// unknown window (0) reaches none. Both counts saturate at the wire's
/// largest Nat ([`NAT_MAX`], about 10^14 tokens).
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

/// The token index (in the theme's token table) of every color slot of
/// the terminal UI, in slot order (`TC.roles`): the ink slots, the surface
/// slots, then the ramp ends, the lift ends and the canvas.
#[must_use]
pub fn roles() -> Vec<usize> {
  Entry::TuiColor.evaluate(Writer::new().tag(2), |reader| reader.list(Reader::count))
}

#[cfg(test)]
#[path = "tui_color_tests.rs"]
mod tests;
