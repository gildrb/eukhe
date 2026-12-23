use eukhe_bend::wire::{Reader, WireError, Writer, NAT_MAX};
use eukhe_bend::{decide, Entry};

/// The decision a request asks for: the index of its constructor in
/// `Ask` of `bend/ffi_run.bend`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ask {
  Reply = 0,
  Ended = 1,
  Prepare = 2,
  Compact = 3,
  Round = 4,
  Recover = 5,
  Poll = 6,
}

/// The answer of the run's entry to the request `ask` with the inputs
/// that `write` writes, as `read` reads it (the whole answer).
pub(super) fn ask<T>(
  ask: Ask,
  write: impl FnOnce(&mut Writer),
  read: impl FnOnce(&mut Reader<'_>) -> Result<T, WireError>,
) -> T {
  decide(
    Entry::Run,
    |writer| {
      writer.tag(ask as u32);
      write(writer);
    },
    read,
  )
}

/// A u64 count as the wire carries it: saturated at its largest Nat.
pub(super) fn saturated(n: u64) -> u64 {
  n.min(NAT_MAX)
}

/// An answer that does not fit the request it answers.
pub(super) fn mismatch(expected: &'static str) -> WireError {
  WireError::Malformed { at: 0, expected }
}

/// An answer that is one Bool.
pub(super) fn bool(reader: &mut Reader<'_>) -> Result<bool, WireError> {
  reader.bool()
}
