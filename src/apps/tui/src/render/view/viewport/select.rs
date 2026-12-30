use std::time::Instant;

use crossterm::event::{
  KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};

use super::{AgentView, Blocks, Position, RowAt, ScrollAmount, ScrollRequest};
use crate::render::selection::{copy_text, highlight, Cell, Event, Pan, Reply, Row, Selection};
use crate::Line;

const ORIGIN: usize = 1 << 32;

#[derive(Debug, Clone, Copy)]
pub(super) struct Shown {
  pub(super) top: RowAt,
  pub(super) rows: usize,
  pub(super) width: usize,
  pub(super) distance: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionKey {
  Pass,
  Spent,
  Copy(String),
}

#[derive(Debug)]
struct Anchor {
  at: RowAt,
  text: Vec<String>,
  to: usize,
  width: usize,
}

impl Anchor {
  fn covered(rows: &[Line], to: usize) -> Vec<String> {
    let last = rows.len().saturating_sub(1);
    rows
      .iter()
      .enumerate()
      .map(|(index, row)| {
        let text = crate::interaction::app::plain_row(row);
        if index == last {
          through(&text, to)
        } else {
          text
        }
      })
      .collect()
  }

  fn starts_at(&self, blocks: &mut Blocks<'_>, at: RowAt) -> bool {
    let rows = blocks.collect(at, self.text.len());
    rows.len() == self.text.len() && Self::covered(&rows, self.to) == self.text
  }

  fn find(&self, blocks: &mut Blocks<'_>) -> Option<RowAt> {
    if self.at.block >= blocks.count() {
      return None;
    }
    if self.starts_at(blocks, self.at) {
      return Some(self.at);
    }
    let mut rows: Vec<usize> = (0..blocks.len(self.at.block)).collect();
    rows.sort_by_key(|row| row.abs_diff(self.at.row));
    rows
      .into_iter()
      .map(|row| RowAt {
        block: self.at.block,
        row,
      })
      .find(|at| self.starts_at(blocks, *at))
  }
}

fn through(text: &str, to: usize) -> String {
  use unicode_segmentation::UnicodeSegmentation;
  let mut out = String::new();
  let mut col = 0usize;
  let mut rest = text;
  while !rest.is_empty() && col <= to {
    if let Some(len) = crate::render::width::escape_len(rest) {
      rest = &rest[len..];
      continue;
    }
    let g = rest.graphemes(true).next().unwrap_or(rest);
    out.push_str(g);
    col += crate::render::width::grapheme_width(g);
    rest = &rest[g.len()..];
  }
  out
}

#[derive(Debug, Default)]
pub(super) struct Select {
  core: Option<Selection>,
  epoch: Option<Instant>,
  off: usize,
  range: Option<(Cell, Cell)>,
  press: Option<Cell>,
  anchor: Option<Anchor>,
  hold: Option<RowAt>,
  copied: Option<String>,
}

impl Select {
  fn step(&mut self, event: &Event<'_>) -> Option<Reply> {
    let reply = self.core.as_mut()?.step(event);
    if let Event::Key | Event::Esc | Event::Wheel | Event::Changed = event {
      self.press = None;
      self.hold = None;
    }
    if reply.sel != self.range {
      self.range = reply.sel;
      self.copied = None;
    }
    if self.span().is_none() {
      self.anchor = None;
    }
    Some(reply)
  }

  fn span(&self) -> Option<(Cell, Cell)> {
    self.range.or_else(|| self.press.map(|at| (at, at)))
  }

  fn id(&self, row: usize) -> Option<usize> {
    row.checked_sub(self.off)
  }

  fn row(&self, id: usize) -> usize {
    id + self.off
  }

  fn anchor(&mut self, blocks: &mut Blocks<'_>, width: usize) {
    self.anchor = self.span().and_then(|(start, end)| {
      let first = self.id(start.row)?;
      let last = self.id(end.row)?;
      let at = blocks.down(RowAt { block: 0, row: 0 }, first);
      let rows = blocks.collect(at, last.saturating_sub(first) + 1);
      Some(Anchor {
        at,
        text: Anchor::covered(&rows, end.col),
        to: end.col,
        width,
      })
    });
  }

  pub(super) fn follow(&mut self, blocks: &mut Blocks<'_>, width: usize) {
    let Some(anchor) = &self.anchor else {
      return;
    };
    let found = if anchor.width == width {
      anchor.find(blocks)
    } else {
      None
    };
    let off = found.zip(self.span()).and_then(|(at, (start, _))| {
      let off = start.row.checked_sub(blocks.id(at))?;
      Some((at, off))
    });
    match (off, self.anchor.as_mut()) {
      (Some((at, off)), Some(anchor)) => {
        anchor.at = at;
        self.off = off;
      }
      _ => {
        self.step(&Event::Changed);
      }
    }
  }

  fn rows(blocks: &mut Blocks<'_>, first: usize, last: usize) -> Vec<Line> {
    blocks.rows_by_id(first, last.saturating_sub(first) + 1)
  }

  pub(super) fn hold(&self) -> Option<RowAt> {
    self.hold
  }

  pub(super) fn paint(&self, blocks: &mut Blocks<'_>, shown: Shown, rows: &mut [Line]) {
    let Some((start, end)) = self.range else {
      return;
    };
    let (Some(first), Some(last)) = (self.id(start.row), self.id(end.row)) else {
      return;
    };
    let top = blocks.id(shown.top);
    for (offset, row) in rows.iter_mut().enumerate() {
      let id = top + offset;
      if (first..=last).contains(&id) {
        let from = if id == first { start.col } else { 0 };
        let to = (id == last).then_some(end.col);
        *row = highlight(row, from, to);
      }
    }
  }

  fn mouse(
    &mut self,
    blocks: &mut Blocks<'_>,
    mut shown: Shown,
    follow: bool,
    kind: MouseEventKind,
    col: usize,
    y: usize,
  ) -> Option<(Reply, Option<String>)> {
    shown.top = blocks.clamp(shown.top);
    let top = blocks.id(shown.top);
    let out = match kind {
      MouseEventKind::Down(MouseButton::Left) => {
        if y >= shown.rows {
          return None;
        }
        let line = Self::rows(blocks, top + y, top + y).pop()?;
        let epoch = *self.epoch.get_or_insert_with(Instant::now);
        let time = u64::try_from(epoch.elapsed().as_millis()).unwrap_or(u64::MAX);
        if self.core.is_none() {
          self.core = Some(Selection::open());
          self.off = ORIGIN;
        }
        let at = Cell {
          row: self.row(top + y),
          col,
        };
        let reply = self.step(&Event::Press {
          at,
          time,
          row: &Row::of(&line),
        })?;
        self.press = Some(at);
        self.hold = follow.then_some(shown.top);
        (reply, None)
      }
      MouseEventKind::Drag(MouseButton::Left) => {
        let hi = top + shown.rows.checked_sub(1)?;
        let reply = self.step(&Event::Drag {
          at: Cell {
            row: self.row(top + y),
            col,
          },
          lo: self.row(top),
          hi: self.row(hi),
        })?;
        (reply, None)
      }
      MouseEventKind::Up(MouseButton::Left) => {
        let rows: Vec<Row> = if let Some((first, last)) = self
          .range
          .and_then(|(start, end)| Some((self.id(start.row)?, self.id(end.row)?)))
        {
          Self::rows(blocks, first, last)
            .iter()
            .map(Row::of)
            .collect()
        } else {
          Vec::new()
        };
        self.press = None;
        self.hold = None;
        let reply = self.step(&Event::Release { rows: &rows })?;
        let copied = reply.copy.as_ref().map(|pieces| copy_text(pieces, &rows));
        if copied.is_some() {
          self.copied.clone_from(&copied);
        }
        (reply, copied)
      }
      _ => return None,
    };
    self.anchor(blocks, shown.width);
    Some(out)
  }

  fn pan_hold(&mut self, blocks: &mut Blocks<'_>, pan: Pan) {
    if let Some(at) = self.hold {
      let at = blocks.clamp(at);
      self.hold = Some(match pan {
        Pan::None => at,
        Pan::Up => blocks.up(at, 1).0,
        Pan::Down => blocks.down(at, 1),
      });
    }
  }
}

impl AgentView {
  pub fn selection_mouse(&mut self, kind: MouseEventKind, column: u16, row: u16) -> Option<String> {
    if self.screen_mode != crate::terminal::screen_mode::ScreenMode::Fullscreen
      || self.pane_mode() == crate::agents::worker_pane::PaneMode::Full
    {
      return None;
    }
    let shown = self.viewport.shown?;
    let follow = self.viewport.position == Position::Follow;
    let (left, top) = self.viewport.origin;
    let col = usize::from(column).saturating_sub(left);
    let y =
      usize::from(row)
        .checked_sub(top)
        .unwrap_or(if matches!(kind, MouseEventKind::Down(_)) {
          shown.rows
        } else {
          0
        });
    let mut select = std::mem::take(&mut self.viewport.select);
    let out = self.with_blocks(shown.width, |blocks| {
      let out = select.mouse(blocks, shown, follow, kind, col, y);
      if let Some((reply, _)) = &out {
        select.pan_hold(blocks, reply.pan);
      }
      out
    });
    let held = select.hold.is_some();
    self.viewport.select = select;
    let (reply, copied) = out?;
    match reply.pan {
      Pan::None => {}
      _ if held => {}
      Pan::Up => self.scroll_viewport(ScrollRequest::Up(ScrollAmount::Rows(1))),
      Pan::Down => self.scroll_viewport(ScrollRequest::Down(ScrollAmount::Rows(1))),
    }
    copied
  }

  pub fn selection_key(&mut self, key: &KeyEvent) -> SelectionKey {
    if key.kind == KeyEventKind::Release {
      return SelectionKey::Pass;
    }
    if let Some(text) = &self.viewport.select.copied {
      let copy = crate::input::keys::key_event_to_id(key).is_some_and(|id| {
        self
          .editor
          .keybindings()
          .matches(&id, "tui.editor.copySelection")
      });
      if copy {
        return SelectionKey::Copy(text.clone());
      }
    }
    let event = if key.code == KeyCode::Esc && key.modifiers == KeyModifiers::NONE {
      Event::Esc
    } else {
      Event::Key
    };
    match self.viewport.select.step(&event) {
      Some(reply) if reply.eat => SelectionKey::Spent,
      _ => SelectionKey::Pass,
    }
  }

  pub fn selection_wheel(&mut self) {
    let _ = self.viewport.select.step(&Event::Wheel);
  }
}
