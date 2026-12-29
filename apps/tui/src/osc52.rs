pub(crate) const MAX_ENCODED_LENGTH: usize = 100_000;

pub(crate) fn carries(text: &str) -> bool {
  text.len().div_ceil(3) * 4 <= MAX_ENCODED_LENGTH
}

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
