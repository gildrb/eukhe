use eukhe_bend::wire::{Reader, WireError, Writer, NAT_MAX};
use eukhe_bend::{expect_core, Entry, Stepper};

use crate::soft_wrap::RowWrap;
use crate::style::{Modifier, Style};
use crate::{Line, Span};

/// A cell: a transcript row id (rows numbered top to bottom from the
/// transcript's first row) and a screen column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cell {
  pub row: usize,
  pub col: usize,
}

/// One transcript row as the model reads it: its glyphs (the text of
/// each, for the copy) and how it sits in a soft-wrapped block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
  wrap: RowWrap,
  /// Each glyph's text and its width on the wire: 0 for a one-cell
  /// blank, else the cells it takes.
  glyphs: Vec<(String, usize)>,
}

impl Row {
  /// The row a rendered transcript line shows.
  pub(crate) fn of(line: &Line) -> Row {
    use unicode_segmentation::UnicodeSegmentation;
    let text = crate::app::plain_row(line);
    let mut glyphs: Vec<(String, usize)> = Vec::new();
    let mut rest = text.as_str();
    while !rest.is_empty() {
      if let Some(len) = crate::width::escape_len(rest) {
        rest = &rest[len..];
        continue;
      }
      let g = rest.graphemes(true).next().unwrap_or(rest);
      rest = &rest[g.len()..];
      match crate::width::grapheme_width(g) {
        // A zero-width cluster rides with the glyph before it.
        0 => {
          if let Some((last, _)) = glyphs.last_mut() {
            last.push_str(g);
          }
        }
        1 if g == " " => glyphs.push((g.to_string(), 0)),
        w => glyphs.push((g.to_string(), w)),
      }
    }
    Row {
      wrap: crate::soft_wrap::row_wrap(line),
      glyphs,
    }
  }

  fn write(&self, w: &mut Writer) {
    w.tag(match self.wrap {
      RowWrap::Single => 0,
      RowWrap::Head => 1,
      RowWrap::Continuation => 2,
    });
    write_glyphs(w, &self.glyphs);
  }
}

fn write_glyphs(w: &mut Writer, glyphs: &[(String, usize)]) {
  w.count(glyphs.len());
  for (_, width) in glyphs {
    w.nat(nat(*width));
  }
}

fn nat(n: usize) -> u64 {
  u64::try_from(n).unwrap_or(NAT_MAX).min(NAT_MAX)
}

fn write_cell(w: &mut Writer, at: Cell) {
  w.nat(nat(at.row)).nat(nat(at.col));
}

/// One input of the selection.
#[derive(Debug)]
pub(crate) enum Event<'a> {
  /// The left button went down on `at` (`time` in ms, `row` the row
  /// under it).
  Press {
    at: Cell,
    time: u64,
    row: &'a Row,
  },
  /// The button moved to `at` while held; `lo..=hi` the transcript rows
  /// on screen.
  Drag {
    at: Cell,
    lo: usize,
    hi: usize,
  },
  /// The button went up; `rows` the rows of the shown range, from its
  /// first row on.
  Release {
    rows: &'a [Row],
  },
  Key,
  Esc,
  Wheel,
  /// The text the selection covers changed, or the width it was laid
  /// out at (rows that only moved are not a change: the view follows
  /// them).
  Changed,
}

impl Event<'_> {
  fn write(&self, w: &mut Writer) {
    match self {
      Event::Press { at, time, row } => {
        w.tag(0);
        write_cell(w, *at);
        w.nat((*time).min(NAT_MAX));
        write_glyphs(w, &row.glyphs);
      }
      Event::Drag { at, lo, hi } => {
        w.tag(1);
        write_cell(w, *at);
        w.nat(nat(*lo)).nat(nat(*hi));
      }
      Event::Release { rows } => {
        w.tag(2).count(rows.len());
        for row in *rows {
          row.write(w);
        }
      }
      Event::Key => {
        w.tag(3);
      }
      Event::Esc => {
        w.tag(4);
      }
      Event::Wheel => {
        w.tag(5);
      }
      Event::Changed => {
        w.tag(6);
      }
    }
  }
}

/// The scroll step a drag asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pan {
  None,
  Up,
  Down,
}

/// Glyphs `from..to` of release row `row`, after a newline when `nl`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Piece {
  pub row: usize,
  pub from: usize,
  pub to: usize,
  pub nl: bool,
}

/// The model's answer to one input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reply {
  /// The range to show, start and end cells both in.
  pub sel: Option<(Cell, Cell)>,
  /// The pieces to copy.
  pub copy: Option<Vec<Piece>>,
  pub pan: Pan,
  /// The input is spent (the app does not see it).
  pub eat: bool,
}

fn read_cell(r: &mut Reader<'_>) -> Result<Cell, WireError> {
  Ok(Cell {
    row: r.count()?,
    col: r.count()?,
  })
}

fn read_reply(r: &mut Reader<'_>) -> Result<Reply, WireError> {
  let sel = r.optional(|r| Ok((read_cell(r)?, read_cell(r)?)))?;
  let copy = r.optional(|r| {
    let n = r.count()?;
    let mut pieces = Vec::with_capacity(n.min(4096));
    for _ in 0..n {
      pieces.push(Piece {
        row: r.count()?,
        from: r.count()?,
        to: r.count()?,
        nl: r.bool()?,
      });
    }
    Ok(pieces)
  })?;
  let pan = match r.tag_of(3, "a Pan tag")? {
    0 => Pan::None,
    1 => Pan::Up,
    _ => Pan::Down,
  };
  let eat = r.bool()?;
  Ok(Reply {
    sel,
    copy,
    pan,
    eat,
  })
}

/// The selection's state, kept in the Bend heap.
#[derive(Debug)]
pub(crate) struct Selection {
  stepper: Stepper,
}

impl Selection {
  /// Nothing selected.
  pub(crate) fn open() -> Selection {
    let opened = Stepper::open_with(Entry::Selection, |_| {}, read_reply);
    let (stepper, _) = expect_core(Entry::Selection, opened);
    Selection { stepper }
  }

  /// Feed one input; the model's answer.
  pub(crate) fn step(&mut self, event: &Event<'_>) -> Reply {
    self.stepper.decide(|w| event.write(w), read_reply)
  }
}

/// The text of `pieces` over the release rows `rows`.
pub(crate) fn copy_text(pieces: &[Piece], rows: &[Row]) -> String {
  let mut text = String::new();
  for piece in pieces {
    if piece.nl {
      text.push('\n');
    }
    if let Some(row) = rows.get(piece.row) {
      let to = piece.to.min(row.glyphs.len());
      for (glyph, _) in row.glyphs.get(piece.from.min(to)..to).unwrap_or_default() {
        text.push_str(glyph);
      }
    }
  }
  text
}

/// `line` with the cells `from..=to` (`to` `None`: to the row's end)
/// shown reversed; zero-width escapes stay where they are.
pub(crate) fn highlight(line: &Line, from: usize, to: Option<usize>) -> Line {
  use unicode_segmentation::UnicodeSegmentation;
  let mark = Style::new().add_modifier(Modifier::REVERSED);
  let mut out: Line = Vec::with_capacity(line.len() + 2);
  let push = |out: &mut Line, style: Style, text: &str| match out.last_mut() {
    Some(last) if last.style == style && crate::width::escape_len(&last.content).is_none() => {
      last.content.push_str(text);
    }
    _ => out.push(Span::styled(text, style)),
  };
  let mut col = 0usize;
  for span in line {
    let mut rest = span.content.as_str();
    while !rest.is_empty() {
      if let Some(len) = crate::width::escape_len(rest) {
        out.push(Span::styled(&rest[..len], span.style));
        rest = &rest[len..];
        continue;
      }
      let g = rest.graphemes(true).next().unwrap_or(rest);
      let w = crate::width::grapheme_width(g);
      let last = col + w.max(1) - 1;
      let inside = last >= from && to.is_none_or(|to| col <= to);
      let style = if inside {
        span.style.patch(mark)
      } else {
        span.style
      };
      push(&mut out, style, g);
      col += w;
      rest = &rest[g.len()..];
    }
  }
  out
}

#[cfg(test)]
#[path = "selection_tests.rs"]
mod tests;
