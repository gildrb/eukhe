/// The encoded-payload cap (TS `MAX_OSC52_ENCODED_LENGTH`): a payload
/// above it is refused rather than desynchronizing the terminal render.
pub(crate) const MAX_ENCODED_LENGTH: usize = 100_000;

/// Whether `text` fits the cap, by length alone: base64 output is
/// exactly `4 * ceil(bytes / 3)` characters, so callers gate on the cap
/// without building the encoding -- a local helper takes the raw
/// payload, and the encoding belongs to the OSC 52 write alone.
pub(crate) fn carries(text: &str) -> bool {
  text.len().div_ceil(3) * 4 <= MAX_ENCODED_LENGTH
}

/// The OSC 52 clipboard sequence for `text` (clipboard selection `c`),
/// or `None` when the encoded payload exceeds the cap.
pub(crate) fn sequence(text: &str) -> Option<String> {
  use base64::Engine;
  if !carries(text) {
    return None;
  }
  let encoded = base64::engine::general_purpose::STANDARD.encode(text);
  Some(format!("\x1b]52;c;{encoded}\x07"))
}

#[cfg(test)]
#[path = "osc52_tests.rs"]
mod tests;
