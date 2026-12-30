use super::*;

fn error(message: &str, provider: &str) -> bool {
  is_overflow(&Reply {
    stop: Stop::Error,
    message,
    provider,
    window: 200_000,
    input: 0,
    cache_read: 0,
    output: 0,
  })
}

/// The verdict comes from the compiled core: a provider's overflow
/// text (in any case, a Kelvin sign for the k), a calm text, and
/// Cerebras' bodyless 400 only from Cerebras.
#[test]
fn the_core_decides_the_overflow() {
  assert_eq!(
    [
      error("400 Prompt is too long", "zai"),
      error("CONTEXT_LENGTH_EXCEEDED", "x"),
      error("exceeded model to\u{212a}en limit", "x"),
      error("Rate limit exceeded: too many tokens", "x"),
      error("400 status code (no body)", "cerebras"),
      error("400 status code (no body)", "openai"),
      is_recoverable_length(Stop::Length, 128, 16),
    ],
    [true, true, true, false, true, false, true]
  );
}
