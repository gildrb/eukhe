use eukhe_bend::wire::{Reader, WireError, Writer, NAT_MAX};
use eukhe_bend::{decide, Entry};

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

pub(super) fn saturated(n: u64) -> u64 {
  n.min(NAT_MAX)
}

pub(super) fn mismatch(expected: &'static str) -> WireError {
  WireError::Malformed { at: 0, expected }
}

pub(super) fn bool(reader: &mut Reader<'_>) -> Result<bool, WireError> {
  reader.bool()
}
