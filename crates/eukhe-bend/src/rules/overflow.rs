use crate::wire::{read_bool, Writer, NAT_MAX};
use crate::Entry;

/// How a reply stopped, as the rule tells the cases apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
  Stop,
  Length,
  /// A tool use or an abort.
  Other,
  Error,
}

impl Stop {
  const fn tag(self) -> u32 {
    self as u32
  }
}

/// One finished reply, as the overflow rule reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reply<'a> {
  pub stop: Stop,
  /// The error message; empty when there is none.
  pub message: &'a str,
  pub provider: &'a str,
  /// The model's context window; 0 when unknown.
  pub window: u64,
  pub input: u64,
  pub cache_read: u64,
  pub output: u64,
}

/// Whether `reply` is a context overflow.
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

/// Whether a reply that stopped with `stop` and `output` tokens ended
/// below the intended output limit `desired` (0: none).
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
#[path = "overflow_tests.rs"]
mod tests;
