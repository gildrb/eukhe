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
  committed: usize,
  pending: Vec<Phase>,
  width: usize,
}

impl Ledger {
  pub(crate) fn width(&self) -> usize {
    self.width
  }

  pub(crate) fn len(&self) -> usize {
    self.committed + self.pending.len()
  }

  pub(crate) fn committed(&self) -> usize {
    self.committed
  }

  pub(super) fn flush_frame(&mut self, width: usize, len: usize, settled: usize) -> Range<usize> {
    const BATCH: usize = 8;
    let start = self.committed;
    let mut events = Vec::new();
    if self.width() != width {
      events.push(Event::Resize(width));
    }
    let mut first = start;
    loop {
      let end = (self.len() + BATCH).min(settled);
      let open_to = if end == settled { len } else { end };
      events.extend((self.len()..open_to).map(|_| Event::Open));
      events.extend((first..end).map(Event::Finish));
      events.push(Event::Flush);
      let committed = self.apply(&events);
      if end == settled {
        return start..committed.end;
      }
      first = end;
      events.clear();
    }
  }

  pub(crate) fn apply(&mut self, events: &[Event]) -> Range<usize> {
    let start = self.committed;
    let (phases, width) = eukhe_bend::decide(
      Entry::Screen,
      |writer| write_run(writer, start, &self.pending, self.width, events),
      read_run,
    );
    let count = phases
      .iter()
      .take_while(|phase| **phase == Phase::Committed)
      .count();
    self.committed += count;
    self.pending.clear();
    self.pending.extend_from_slice(&phases[count..]);
    self.width = width;
    start..self.committed
  }

  pub(crate) fn truncate(&mut self, len: usize) {
    self.committed = self.committed.min(len);
    self.pending.truncate(len - self.committed);
  }
}

#[cfg(test)]
mod tests;
