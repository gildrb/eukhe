use crate::wire::{read_bool, Writer, NAT_MAX};
use crate::Entry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
  Stop,
  Length,
  Other,
  Error,
}

impl Stop {
  const fn tag(self) -> u32 {
    self as u32
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reply<'a> {
  pub stop: Stop,
  pub message: &'a str,
  pub provider: &'a str,
  pub window: u64,
  pub input: u64,
  pub cache_read: u64,
  pub output: u64,
}

#[must_use]
pub fn is_overflow(reply: &Reply<'_>) -> bool {
  let mut request = Writer::new();
  request
    .tag(0)
    .tag(reply.stop.tag())
    .prefix(reply.message)
    .prefix(reply.provider)
    .nat(reply.window.min(NAT_MAX))
    .nat(reply.input.min(NAT_MAX))
    .nat(reply.cache_read.min(NAT_MAX))
    .nat(reply.output.min(NAT_MAX));
  Entry::Overflow.evaluate(&mut request, read_bool)
}

#[must_use]
pub fn is_recoverable_length(stop: Stop, desired: u64, output: u64) -> bool {
  let mut request = Writer::new();
  request
    .tag(1)
    .tag(stop.tag())
    .nat(desired.min(NAT_MAX))
    .nat(output.min(NAT_MAX));
  Entry::Overflow.evaluate(&mut request, read_bool)
}

#[cfg(test)]
mod tests {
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
}
