use super::frame::{ChatFrame, FrameStart};
use super::AgentView;
use crate::agents::worker_pane::Placement;
use crate::preferences::theme::ThemeColor;
use crate::terminal::inline_term::LiveCursor;
use crate::terminal::screen_mode::WheelDirection;
use crate::Line;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollAmount {
  Rows(usize),
  Page,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollRequest {
  Up(ScrollAmount),
  Down(ScrollAmount),
  Top,
  Bottom,
}

impl ScrollRequest {
  #[must_use]
  pub fn wheel(direction: WheelDirection) -> Self {
    let rows = ScrollAmount::Rows(crate::terminal::screen_mode::WHEEL_ROWS);
    match direction {
      WheelDirection::Up => ScrollRequest::Up(rows),
      WheelDirection::Down => ScrollRequest::Down(rows),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RowAt {
  block: usize,
  row: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Position {
  #[default]
  Follow,
  Anchored(RowAt),
}

#[derive(Debug, Default)]
pub(crate) struct Viewport {
  position: Position,
  pending: Vec<ScrollRequest>,
  settled: Vec<Option<Vec<Line>>>,
  pub(super) stale: bool,
  shown: Option<select::Shown>,
  select: select::Select,
  origin: (usize, usize),
}

impl Viewport {
  pub(super) fn replace(&mut self, why: super::TranscriptBreak) {
    match why {
      super::TranscriptBreak::Session | super::TranscriptBreak::Branch => {
        *self = Self::default();
        self.stale = true;
      }
      super::TranscriptBreak::Resync | super::TranscriptBreak::Rebuild => self.settled.clear(),
    }
  }

  fn settled_entries(&self) -> usize {
    self.settled.len().saturating_sub(1)
  }

  pub(super) fn forget(&mut self, index: usize) {
    if let Some(slot) = self.settled.get_mut(index + 1) {
      *slot = None;
    }
  }

  pub(super) fn forget_from(&mut self, index: usize) {
    self.settled.truncate(index + 1);
  }
}

struct Blocks<'a> {
  view: &'a AgentView,
  width: usize,
  settled: &'a mut Vec<Option<Vec<Line>>>,
  live: Vec<Option<Vec<Line>>>,
}

impl Blocks<'_> {
  fn count(&self) -> usize {
    self.settled.len() + self.live.len()
  }

  fn rows(&mut self, block: usize) -> &[Line] {
    let settled = self.settled.len();
    let (view, width) = (self.view, self.width);
    if block >= settled {
      return self.live[block - settled].get_or_insert_with(|| {
        let index = block - settled + settled.saturating_sub(1);
        if index < view.chat.len() {
          view.render_entry_at(index, width)
        } else {
          view.render_transcript_tail(width)
        }
      });
    }
    self.settled[block].get_or_insert_with(|| {
      if let Some(index) = block.checked_sub(1) {
        view.render_entry_at(index, width)
      } else {
        view.splash_rows(width)
      }
    })
  }

  fn len(&mut self, block: usize) -> usize {
    self.rows(block).len()
  }

  fn id(&mut self, at: RowAt) -> usize {
    (0..at.block).map(|block| self.len(block)).sum::<usize>() + at.row
  }

  fn rows_by_id(&mut self, id: usize, count: usize) -> Vec<Line> {
    let at = self.down(RowAt { block: 0, row: 0 }, id);
    self.collect(at, count)
  }

  fn end(&self) -> RowAt {
    RowAt {
      block: self.count(),
      row: 0,
    }
  }

  fn clamp(&mut self, at: RowAt) -> RowAt {
    if at.block >= self.count() {
      return self.end();
    }
    RowAt {
      block: at.block,
      row: at.row.min(self.len(at.block).saturating_sub(1)),
    }
  }

  fn rows_from(&mut self, at: RowAt) -> usize {
    let mut total = 0;
    for block in at.block..self.count() {
      total += self.len(block);
    }
    total.saturating_sub(at.row)
  }

  fn up(&mut self, mut at: RowAt, mut n: usize) -> (RowAt, usize) {
    let requested = n;
    loop {
      if n <= at.row {
        at.row -= n;
        return (at, requested);
      }
      n -= at.row;
      loop {
        if at.block == 0 {
          return (RowAt { block: 0, row: 0 }, requested - n);
        }
        at.block -= 1;
        let len = self.len(at.block);
        if len > 0 {
          at.row = len - 1;
          break;
        }
      }
      n -= 1;
    }
  }

  fn down(&mut self, mut at: RowAt, mut n: usize) -> RowAt {
    while at.block < self.count() {
      let remaining = self.len(at.block).saturating_sub(at.row);
      if n < remaining {
        at.row += n;
        return at;
      }
      n -= remaining;
      at.block += 1;
      at.row = 0;
    }
    self.end()
  }

  fn collect(&mut self, mut at: RowAt, count: usize) -> Vec<Line> {
    let mut out = Vec::with_capacity(count);
    while out.len() < count && at.block < self.count() {
      let rows = self.rows(at.block);
      let from = at.row.min(rows.len());
      let take = (count - out.len()).min(rows.len() - from);
      out.extend_from_slice(&rows[from..from + take]);
      at.block += 1;
      at.row = 0;
    }
    out
  }

  fn scroll(&mut self, shown: select::Shown, requests: &[ScrollRequest]) -> Position {
    if requests.last() == Some(&ScrollRequest::Bottom) {
      return Position::Follow;
    }
    let mut at = self.clamp(shown.top);
    let mut distance = shown.distance;
    let window = shown.rows + usize::from(distance > 0);
    let page = window.saturating_sub(2).max(1);
    let rows = |amount: ScrollAmount| match amount {
      ScrollAmount::Rows(rows) => rows,
      ScrollAmount::Page => page,
    };
    for request in requests {
      match *request {
        ScrollRequest::Up(amount) => {
          let (top, moved) = self.up(at, rows(amount));
          at = top;
          distance += moved;
        }
        ScrollRequest::Top => {
          distance += self.id(at);
          at = RowAt { block: 0, row: 0 };
        }
        ScrollRequest::Down(amount) => {
          let moved = rows(amount).min(distance);
          at = self.down(at, moved);
          distance -= moved;
        }
        ScrollRequest::Bottom => {
          at = self.down(at, distance);
          distance = 0;
        }
      }
    }
    if distance == 0 {
      Position::Follow
    } else {
      Position::Anchored(at)
    }
  }
}

impl AgentView {
  pub fn scroll_viewport(&mut self, request: ScrollRequest) {
    if self.screen_mode != crate::terminal::screen_mode::ScreenMode::Fullscreen {
      return;
    }
    if self.viewport.shown.is_none()
      || self.pane_mode() == crate::agents::worker_pane::PaneMode::Full
    {
      if request == ScrollRequest::Bottom {
        self.viewport.pending.clear();
        self.viewport.position = Position::Follow;
      }
    } else {
      self.viewport.pending.push(request);
    }
  }

  pub fn compose_fullscreen(&mut self, width: usize, height: usize) -> ChatFrame {
    match self.layout {
      crate::status::studio::Layout::Terminal => {
        self.viewport.origin = (0, 0);
        self.compose_window(width, height)
      }
      crate::status::studio::Layout::Studio => {
        let column = crate::status::studio::column(width);
        let mut live = vec![
          crate::status::studio::title_bar(&self.chrome, &self.theme, width),
          Vec::new(),
        ];
        live.truncate(height);
        let top = live.len();
        let frame = self.compose_window(column.width, height - top);
        self.viewport.origin = (column.margin, top);
        live.extend(crate::status::studio::shift(frame.live, column.margin));
        ChatFrame {
          live,
          cursor: frame.cursor.map(|cursor| LiveCursor {
            row: cursor.row + top,
            col: cursor.col + column.margin,
          }),
          ..frame
        }
      }
    }
  }

  fn compose_window(&mut self, width: usize, height: usize) -> ChatFrame {
    self.refresh_loader();
    let start = self.begin_fullscreen_frame(self.transcript_width(width));
    if start != FrameStart::Continue {
      self.viewport.settled.clear();
    }
    self.advance_paces();
    let mut settled = self.viewport.settled_entries();
    while settled < self.chat.len() && self.entry_settled(settled) {
      settled += 1;
    }
    self.viewport.settled.resize_with(settled + 1, || None);
    let (mut dock, editor_focused) = self.compose_dock(width);
    let clipped = dock.len().saturating_sub(height);
    dock.drain(..clipped);
    let mut toasts = self.toast_rows(width);
    toasts.truncate(height - dock.len());
    let window = height - dock.len() - toasts.len();
    let mut live = self.transcript_with_worker(width, window);
    let cursor = self
      .dock_cursor
      .filter(|_| editor_focused)
      .and_then(|(row, col)| row.checked_sub(clipped).map(|row| (row, col)))
      .map(|(row, col)| LiveCursor {
        row: window + toasts.len() + row,
        col,
      });
    live.extend(toasts);
    live.extend(dock);
    ChatFrame {
      start,
      history: Vec::new(),
      live,
      cursor,
    }
  }

  fn transcript_width(&self, width: usize) -> usize {
    match self.pane_placement(width, 0) {
      Placement::Right { width: pane } => width - pane - 1,
      Placement::None | Placement::Bottom { .. } | Placement::Full => width,
    }
  }

  fn pane_placement(&self, width: usize, window: usize) -> Placement {
    crate::agents::worker_pane::placement(self.pane_mode(), width, window, /*split*/ true)
  }

  fn transcript_with_worker(&mut self, width: usize, window: usize) -> Vec<Line> {
    match self.pane_placement(width, window) {
      Placement::None => self.transcript_window(width, window),
      Placement::Right { width: pane_width } => {
        let main_width = width - pane_width - 1;
        let main = self.transcript_window(main_width, window);
        let pane = self.pane_rows(pane_width, window);
        crate::agents::worker_pane::beside(main, pane, main_width, &self.theme)
      }
      Placement::Bottom { rows } => {
        let mut main = self.transcript_window(width, window - rows);
        main.extend(self.pane_rows(width, rows));
        main
      }
      Placement::Full => self.pane_rows(width, window),
    }
  }

  fn transcript_window(&mut self, width: usize, window: usize) -> Vec<Line> {
    let pending = std::mem::take(&mut self.viewport.pending);
    let previous = self.viewport.shown;
    let mut position = self.viewport.position;
    let mut select = std::mem::take(&mut self.viewport.select);
    let (mut rows, shown) = self.with_blocks(width, |blocks| {
      if let Some(shown) = previous.filter(|_| !pending.is_empty()) {
        position = blocks.scroll(shown, &pending);
      }
      let mut distance = 0;
      if let Position::Anchored(at) = position {
        let at = blocks.clamp(at);
        distance = blocks.rows_from(at).saturating_sub(window);
        position = if distance == 0 {
          Position::Follow
        } else {
          Position::Anchored(at)
        };
      }
      select.follow(blocks, width);
      let (mut rows, top) = match position {
        Position::Anchored(_) | Position::Follow if window == 0 => {
          (Vec::new(), RowAt { block: 0, row: 0 })
        }
        Position::Follow => {
          let (bottom, _) = blocks.up(blocks.end(), window);
          let top = match select.hold() {
            Some(at) if blocks.id(at) < blocks.id(bottom) => at,
            _ => bottom,
          };
          (blocks.collect(top, window), top)
        }
        Position::Anchored(at) => (blocks.collect(at, window - 1), at),
      };
      let shown = select::Shown {
        top,
        rows: rows.len(),
        width,
        distance,
      };
      select.paint(blocks, shown, &mut rows);
      if distance > 0 && window > 0 {
        rows.push(blocks.view.more_below_row(distance + 1, width));
      }
      (rows, shown)
    });
    crate::terminal::screen_mode::fill_height(&mut rows, window);
    self.viewport.select = select;
    self.viewport.shown = (window > 0).then_some(shown);
    self.viewport.position = position;
    rows
  }

  fn with_blocks<R>(&mut self, width: usize, f: impl FnOnce(&mut Blocks<'_>) -> R) -> R {
    let live: Vec<Option<Vec<Line>>> = vec![
      None;
      self
        .chat
        .len()
        .saturating_sub(self.viewport.settled_entries())
        + 1
    ];
    let mut settled = std::mem::take(&mut self.viewport.settled);
    let out = f(&mut Blocks {
      view: self,
      width,
      settled: &mut settled,
      live,
    });
    self.viewport.settled = settled;
    out
  }

  fn more_below_row(&self, below: usize, width: usize) -> Line {
    use std::fmt::Write as _;
    let mut text = format!("v {below} more below");
    if let Some(key) = self.editor.keybindings().first_label("tui.viewport.bottom") {
      let _ = write!(text, " - {key} to follow");
    }
    vec![self.theme.fg(
      ThemeColor::Dim,
      crate::render::width::truncate_to_width(&text, width, ""),
    )]
  }
}

mod select;

pub use select::SelectionKey;

#[cfg(test)]
mod tests;
