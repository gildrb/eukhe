use std::ops::Range;

use eukhe_bend::wire::{Reader, WireError, Writer, NAT_MAX};
use eukhe_bend::Entry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
  Active,
  Final,
  Committed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
  Open,
  Finish(usize),
  Flush,
  Resize(usize),
}

fn phase_tag(phase: Phase) -> u32 {
  match phase {
    Phase::Active => 0,
    Phase::Final => 1,
    Phase::Committed => 2,
  }
}

fn wire_width(width: usize) -> u64 {
  u64::try_from(width).map_or(NAT_MAX, |width| width.min(NAT_MAX))
}

fn write_run(writer: &mut Writer, first: usize, phases: &[Phase], width: usize, events: &[Event]) {
  writer.tag(0).count(phases.len());
  for (offset, phase) in phases.iter().enumerate() {
    writer.count(first + offset).tag(phase_tag(*phase)).nat(0);
  }
  writer
    .count(first + phases.len())
    .nat(wire_width(width))
    .count(events.len());
  for event in events {
    match *event {
      Event::Open => writer.tag(0),
      Event::Finish(id) => writer.tag(2).count(id),
      Event::Flush => writer.tag(3),
      Event::Resize(width) => writer.tag(4).nat(wire_width(width)),
    };
  }
}

fn read_run(reader: &mut Reader<'_>) -> Result<(Vec<Phase>, usize), WireError> {
  let blocks = reader.count()?;
  let mut phases = Vec::with_capacity(blocks);
  for _ in 0..blocks {
    let _id = reader.nat()?;
    phases.push(match reader.tag_of(3, "a block state")? {
      0 => Phase::Active,
      1 => Phase::Final,
      2..=u32::MAX => Phase::Committed,
    });
    let _len = reader.nat()?;
  }
  let _next = reader.nat()?;
  let width = reader.count()?;
  Ok((phases, width))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Ledger {
  blocks: Vec<Phase>,
  width: usize,
}

impl Ledger {
  pub(crate) fn width(&self) -> usize {
    self.width
  }

  pub(crate) fn len(&self) -> usize {
    self.blocks.len()
  }

  pub(crate) fn committed(&self) -> usize {
    self
      .blocks
      .iter()
      .take_while(|phase| **phase == Phase::Committed)
      .count()
  }

  pub(crate) fn apply(&mut self, events: &[Event]) -> Range<usize> {
    let start = self.committed();
    let (phases, width) = eukhe_bend::decide(
      Entry::Screen,
      |writer| write_run(writer, start, &self.blocks[start..], self.width, events),
      read_run,
    );
    self.blocks.truncate(start);
    self.blocks.extend(phases);
    self.width = width;
    start..self.committed()
  }

  pub(crate) fn truncate(&mut self, len: usize) {
    self.blocks.truncate(len);
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_flush_commits_up_to_the_first_active_block() {
    let mut ledger = Ledger::default();
    let committed = ledger.apply(&[
      Event::Open,
      Event::Open,
      Event::Open,
      Event::Finish(0),
      Event::Finish(2),
      Event::Flush,
    ]);
    assert_eq!(committed, 0..1);
    assert_eq!(ledger.apply(&[Event::Finish(0)]), 1..1);
    assert_eq!(
      ledger,
      Ledger {
        blocks: vec![Phase::Committed, Phase::Active, Phase::Final],
        width: 0,
      }
    );
    assert_eq!(ledger.apply(&[Event::Finish(1), Event::Flush]), 1..3);
    assert_eq!(ledger.committed(), 3);
  }
}
