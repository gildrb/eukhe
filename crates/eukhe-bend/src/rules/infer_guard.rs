use crate::wire::{Reader, WireError};
use crate::{expect_core, Entry, Stepper};

/// Where the guard cut its stream (`Cuts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cut {
  /// The chunks read, including the one that completed the window.
  pub chunks: u64,
  /// The shortest period of the window, in chunks (1: one chunk
  /// repeated).
  pub period: u32,
}

/// The guard of one stream with a window of `limit` chunks: the chunk
/// that makes the last `limit` chunks periodic, with a period of at most
/// `max(1, limit / 4)`, cuts it.
#[derive(Debug)]
pub struct Guard {
  core: Stepper,
}

impl Guard {
  /// A guard that read no chunk yet.
  #[must_use]
  pub fn new(limit: u32) -> Guard {
    let opened = Stepper::open_with(
      Entry::InferGuard,
      |w| {
        w.u32(limit);
      },
      |_| Ok(()),
    );
    let (core, ()) = expect_core(Entry::InferGuard, opened);
    Guard { core }
  }

  /// Read the next chunk, by its id (below [`crate::wire::NAT_MAX`]: an
  /// id per distinct chunk of one stream); the cut when it completes a
  /// periodic window. A cut stream stays cut: every later chunk answers
  /// the same cut.
  pub fn feed(&mut self, chunk: u64) -> Option<Cut> {
    self.core.decide(
      |w| {
        w.nat(chunk);
      },
      get_cut,
    )
  }
}

/// The guard's answer: the cut when it made one.
fn get_cut(reader: &mut Reader<'_>) -> Result<Option<Cut>, WireError> {
  Ok(if reader.tag_of(2, "a guard's answer")? == 0 {
    None
  } else {
    Some(Cut {
      chunks: reader.nat()?,
      period: reader.u32()?,
    })
  })
}

#[cfg(test)]
#[path = "infer_guard_tests.rs"]
mod tests;
