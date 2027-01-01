use eukhe_bend::wire::{Reader, WireError, Writer, NAT_MAX};
use eukhe_bend::{decide, Entry};

use super::selector::{LineRange, Selector};
use crate::text::Projection;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Gate {
  Go,
  NotUtf8,
  Binary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Span {
  pub(super) start: usize,
  pub(super) end: usize,
  pub(super) gap: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Note {
  Beyond { line: u64 },
  Remain { count: u64, next: u64 },
  RangeBeyond { start: u64, end: Option<u64> },
  TooBig,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct View {
  pub(super) total: usize,
  pub(super) raw: bool,
  pub(super) spans: Vec<Span>,
  pub(super) notes: Vec<Note>,
  pub(super) tag: bool,
}

#[expect(
  clippy::struct_excessive_bools,
  reason = "the four facts the gate reads (model `gate`), each a yes or no"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Facts {
  pub(super) raw: bool,
  pub(super) utf8: bool,
  pub(super) utf16: bool,
  pub(super) nul: bool,
}

pub(super) fn gate(facts: Facts) -> Gate {
  decide(
    Entry::DocRows,
    |request| {
      request
        .tag(0)
        .bool(facts.raw)
        .bool(facts.utf8)
        .bool(facts.utf16)
        .bool(facts.nul);
    },
    read_gate,
  )
}

fn read_gate(reader: &mut Reader<'_>) -> Result<Gate, WireError> {
  Ok(match reader.tag_of(3, "a read gate")? {
    0 => Gate::Go,
    1 => Gate::NotUtf8,
    _ => Gate::Binary,
  })
}

fn line(request: &mut Writer, n: u64) -> &mut Writer {
  request.nat(n.min(NAT_MAX))
}

fn put_range(request: &mut Writer, range: &LineRange) {
  line(request, range.start_line).optional(range.end_line, line);
}

fn put_selector(request: &mut Writer, selector: &Selector) {
  match selector {
    Selector::Whole => {
      request.tag(0);
    }
    Selector::Raw => {
      request.tag(1);
    }
    Selector::Lines { ranges, raw } => {
      request.tag(2).count(ranges.len());
      for range in ranges {
        put_range(request, range);
      }
      request.bool(*raw);
    }
  }
}

pub(super) fn view(
  selector: &Selector,
  utf8: bool,
  over: bool,
  pieces: usize,
  ended: bool,
) -> View {
  decide(
    Entry::DocPage,
    |request| {
      put_selector(request, selector);
      request.bool(utf8).bool(over).count(pieces).bool(ended);
    },
    read_view,
  )
}

fn read_note(reader: &mut Reader<'_>) -> Result<Note, WireError> {
  Ok(match reader.tag_of(4, "a read notice")? {
    0 => Note::Beyond {
      line: reader.nat()?,
    },
    1 => Note::Remain {
      count: reader.nat()?,
      next: reader.nat()?,
    },
    2 => Note::RangeBeyond {
      start: reader.nat()?,
      end: if reader.maybe()? {
        Some(reader.nat()?)
      } else {
        None
      },
    },
    _ => Note::TooBig,
  })
}

fn read_view(reader: &mut Reader<'_>) -> Result<View, WireError> {
  let total = reader.count()?;
  let raw = reader.bool()?;
  let spans = (0..reader.count()?)
    .map(|_| {
      Ok(Span {
        start: reader.count()?,
        end: reader.count()?,
        gap: reader.bool()?,
      })
    })
    .collect::<Result<Vec<_>, WireError>>()?;
  let notes = (0..reader.count()?)
    .map(|_| read_note(reader))
    .collect::<Result<Vec<_>, WireError>>()?;
  let tag = reader.bool()?;
  Ok(View {
    total,
    raw,
    spans,
    notes,
    tag,
  })
}

pub(crate) fn line_count(lines: &Projection<'_>) -> usize {
  let pieces = lines.lines.len();
  let ended = pieces > 1 && lines.lines.last().is_some_and(|line| line.text.is_empty());
  view(&Selector::Whole, true, false, pieces, ended).total
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;
