//! The fullscreen chat frame: exactly `height` rows, a transcript window
//! on top and the dock below it. The window shows the whole transcript
//! (splash, every entry, the tail) through a scroll position that
//! follows the bottom until the user scrolls up (and holds still while a
//! mouse press over it is held, so a selection being made stays put).
//!
//! The transcript is a list of blocks: block 0 is the splash, block
//! `i + 1` is chat entry `i`, and the last block is the tail (pending
//! bash cards, loaders). Settled blocks render once, when the window
//! first reaches them, and their rows are kept; unsettled entries and
//! the tail render every frame, as inline mode does. A frame walks only
//! the blocks the window and its "more below" count need.

use super::frame::{ChatFrame, FrameStart};
use super::AgentView;
use crate::inline_term::LiveCursor;
use crate::screen_mode::WheelDirection;
use crate::theme::ThemeColor;
use crate::worker_pane::{PaneMode, Placement};
use crate::Line;

/// How far one scroll request moves the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollAmount {
    Rows(usize),
    /// The transcript rows a scrolled window shows (the indicator row
    /// takes one) minus one, so one row stays in view across a page.
    Page,
}

/// One scroll request against the fullscreen transcript window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollRequest {
    Up(ScrollAmount),
    Down(ScrollAmount),
    /// The first transcript row.
    Top,
    /// The bottom, following new output.
    Bottom,
}

impl ScrollRequest {
    /// One wheel notch.
    #[must_use]
    pub fn wheel(direction: WheelDirection) -> Self {
        let rows = ScrollAmount::Rows(crate::screen_mode::WHEEL_ROWS);
        match direction {
            WheelDirection::Up => ScrollRequest::Up(rows),
            WheelDirection::Down => ScrollRequest::Down(rows),
        }
    }
}

/// A transcript row: a block and a row within it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RowAt {
    block: usize,
    row: usize,
}

/// Where the window is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Position {
    /// The window shows the last rows and moves with new output.
    #[default]
    Follow,
    /// The window's first row; new output below does not move it.
    Anchored(RowAt),
}

/// The fullscreen window state an [`AgentView`] keeps between frames.
#[derive(Debug, Default)]
pub(crate) struct Viewport {
    position: Position,
    /// Requests since the last frame; the frame applies them against
    /// its own geometry.
    pending: Vec<ScrollRequest>,
    /// Rows of the settled blocks: the splash, then the settled prefix of
    /// the chat, filled on first use. Fullscreen keeps its own settled
    /// prefix: nothing it shows enters the native scrollback.
    settled: Vec<Option<Vec<Line>>>,
    /// The terminal changed size or the chat was replaced: the next
    /// fullscreen frame paints in full.
    pub(super) stale: bool,
    /// The last frame's transcript window: where a mouse cell lands.
    shown: Option<select::Shown>,
    /// The in-app text selection (`viewport_select.rs`).
    select: select::Select,
    /// The screen cell the frame's column starts at (columns, rows): the
    /// studio layout's title bar and margin move it off (0, 0).
    origin: (usize, usize),
}

impl Viewport {
    /// The chat entries whose rows the window caches.
    fn settled_entries(&self) -> usize {
        self.settled.len().saturating_sub(1)
    }

    /// Chat entry `index` changed: render it again when shown.
    pub(super) fn forget(&mut self, index: usize) {
        if let Some(slot) = self.settled.get_mut(index + 1) {
            *slot = None;
        }
    }

    /// The chat entries from `index` on left: drop their cached rows.
    pub(super) fn forget_from(&mut self, index: usize) {
        self.settled.truncate(index + 1);
    }
}

/// The blocks of one frame.
struct Blocks<'a> {
    view: &'a AgentView,
    width: usize,
    settled: &'a mut Vec<Option<Vec<Line>>>,
    /// The unsettled entries, then the tail.
    live: Vec<Vec<Line>>,
}

impl Blocks<'_> {
    fn count(&self) -> usize {
        self.settled.len() + self.live.len()
    }

    fn rows(&mut self, block: usize) -> &[Line] {
        let settled = self.settled.len();
        if block >= settled {
            return &self.live[block - settled];
        }
        let (view, width) = (self.view, self.width);
        self.settled[block].get_or_insert_with(|| match block.checked_sub(1) {
            Some(index) => view.render_entry_at(index, width),
            None => view.splash_rows(width),
        })
    }

    fn len(&mut self, block: usize) -> usize {
        self.rows(block).len()
    }

    /// The transcript row id of `at`: rows counted from the first.
    fn id(&mut self, at: RowAt) -> usize {
        (0..at.block).map(|block| self.len(block)).sum::<usize>() + at.row
    }

    /// Up to `count` rows from the row with id `id` on.
    fn rows_by_id(&mut self, id: usize, count: usize) -> Vec<Line> {
        let at = self.down(RowAt { block: 0, row: 0 }, id);
        self.collect(at, count)
    }

    /// One past the last row.
    fn end(&self) -> RowAt {
        RowAt {
            block: self.count(),
            row: 0,
        }
    }

    /// Rows from `at` to the end.
    fn rows_from(&mut self, at: RowAt) -> usize {
        let mut total = 0;
        for block in at.block..self.count() {
            total += self.len(block);
        }
        total.saturating_sub(at.row)
    }

    /// The row `n` rows above `at`, clamped at the first row.
    fn up(&mut self, mut at: RowAt, mut n: usize) -> RowAt {
        loop {
            if n <= at.row {
                at.row -= n;
                return at;
            }
            n -= at.row;
            loop {
                if at.block == 0 {
                    return RowAt { block: 0, row: 0 };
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

    /// The row `n` rows below `at`, clamped at the end.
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

    /// Up to `count` rows from `at` on.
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

    /// Apply one request to `position` for a window of `window` rows.
    fn scroll(&mut self, position: Position, request: ScrollRequest, window: usize) -> Position {
        let page = window.saturating_sub(2).max(1);
        let rows = |amount: ScrollAmount| match amount {
            ScrollAmount::Rows(rows) => rows,
            ScrollAmount::Page => page,
        };
        match (request, position) {
            (ScrollRequest::Up(amount), Position::Follow) => {
                let top = self.up(self.end(), window);
                Position::Anchored(self.up(top, rows(amount)))
            }
            (ScrollRequest::Up(amount), Position::Anchored(at)) => {
                Position::Anchored(self.up(at, rows(amount)))
            }
            (ScrollRequest::Down(_), Position::Follow) | (ScrollRequest::Bottom, _) => {
                Position::Follow
            }
            (ScrollRequest::Down(amount), Position::Anchored(at)) => {
                Position::Anchored(self.down(at, rows(amount)))
            }
            (ScrollRequest::Top, _) => Position::Anchored(RowAt { block: 0, row: 0 }),
        }
    }
}

impl AgentView {
    /// Queue a scroll of the fullscreen transcript window; the next
    /// fullscreen frame applies it. Inline, nothing scrolls.
    pub fn scroll_viewport(&mut self, request: ScrollRequest) {
        if self.screen_mode == crate::screen_mode::ScreenMode::Fullscreen {
            self.viewport.pending.push(request);
        }
    }

    /// Compose the fullscreen frame for a `width` x `height` terminal:
    /// exactly `height` live rows and no history. The terminal layout
    /// gives the window the whole pane; the studio layout puts its title
    /// bar on top and the window in the centered column under it.
    pub fn compose_fullscreen(&mut self, width: usize, height: usize) -> ChatFrame {
        match self.layout {
            crate::studio::Layout::Terminal => {
                self.viewport.origin = (0, 0);
                self.compose_window(width, height)
            }
            crate::studio::Layout::Studio => {
                let column = crate::studio::column(width);
                let mut live = vec![
                    crate::studio::title_bar(&self.chrome, &self.theme, width),
                    Vec::new(),
                ];
                live.truncate(height);
                let top = live.len();
                let frame = self.compose_window(column.width, height - top);
                self.viewport.origin = (column.margin, top);
                live.extend(crate::studio::shift(frame.live, column.margin));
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

    /// The frame's column, `width` x `height`: the dock is laid out
    /// first; the toasts sit above it; the transcript window takes the
    /// rest. A reshaped frame asks the terminal for a full repaint.
    fn compose_window(&mut self, width: usize, height: usize) -> ChatFrame {
        self.refresh_loader();
        // The transcript's own width: the worker pane's right split
        // takes its columns (and a separator) off it.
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

    /// The columns the transcript window renders at: the whole width, or
    /// what the worker pane's right split leaves (`crate::worker_pane`).
    fn transcript_width(&self, width: usize) -> usize {
        match self.worker_placement(width, 0) {
            Placement::Right { width: pane } => width - pane - 1,
            Placement::None | Placement::Bottom { .. } | Placement::Full => width,
        }
    }

    /// Where the worker pane goes in a `width` x `window` transcript area.
    fn worker_placement(&self, width: usize, window: usize) -> Placement {
        let mode = self
            .worker_pane
            .as_ref()
            .map_or(PaneMode::Hidden, |pane| pane.mode);
        crate::worker_pane::placement(mode, width, window, /*split*/ true)
    }

    /// The transcript window with the worker pane laid in: beside it, under
    /// it, or in its place; exactly `window` rows of `width`.
    fn transcript_with_worker(&mut self, width: usize, window: usize) -> Vec<Line> {
        match self.worker_placement(width, window) {
            Placement::None => self.transcript_window(width, window),
            Placement::Right { width: pane_width } => {
                let main_width = width - pane_width - 1;
                let main = self.transcript_window(main_width, window);
                let pane = crate::worker_pane::pane_rows(self, pane_width, window);
                crate::worker_pane::beside(main, pane, main_width, &self.theme)
            }
            Placement::Bottom { rows } => {
                let mut main = self.transcript_window(width, window - rows);
                main.extend(crate::worker_pane::pane_rows(self, width, rows));
                main
            }
            Placement::Full => crate::worker_pane::pane_rows(self, width, window),
        }
    }

    /// The transcript window: exactly `window` rows.
    fn transcript_window(&mut self, width: usize, window: usize) -> Vec<Line> {
        let pending = std::mem::take(&mut self.viewport.pending);
        let mut position = self.viewport.position;
        let mut select = std::mem::take(&mut self.viewport.select);
        let (mut rows, shown) = self.with_blocks(width, |blocks| {
            for request in pending {
                position = blocks.scroll(position, request, window);
            }
            if let Position::Anchored(at) = position {
                if blocks.rows_from(at) <= window {
                    position = Position::Follow;
                }
            }
            let (mut rows, top) = match position {
                Position::Anchored(_) | Position::Follow if window == 0 => {
                    (Vec::new(), RowAt { block: 0, row: 0 })
                }
                Position::Follow => {
                    // A held press keeps a following window where it was:
                    // new output does not move the rows under the pointer.
                    let bottom = blocks.up(blocks.end(), window);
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
            };
            select.paint(blocks, shown, &mut rows);
            if let (Position::Anchored(at), true) = (position, window > 0) {
                let below = blocks.rows_from(at) - (window - 1);
                rows.push(blocks.view.more_below_row(below, width));
            }
            (rows, shown)
        });
        crate::screen_mode::fill_height(&mut rows, window);
        self.viewport.select = select;
        self.viewport.shown = Some(shown);
        self.viewport.position = position;
        rows
    }

    /// Run `f` over this frame's blocks at `width` (the settled rows
    /// cached, the live entries and the tail rendered now).
    fn with_blocks<R>(&mut self, width: usize, f: impl FnOnce(&mut Blocks<'_>) -> R) -> R {
        let mut live: Vec<Vec<Line>> = (self.viewport.settled_entries()..self.chat.len())
            .map(|index| self.render_entry_at(index, width))
            .collect();
        live.push(self.render_transcript_tail(width));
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

    /// The dim `v N more below` row under a scrolled-up window.
    fn more_below_row(&self, below: usize, width: usize) -> Line {
        use std::fmt::Write as _;
        let mut text = format!("v {below} more below");
        if let Some(key) = self.editor.keybindings().first_key("tui.viewport.bottom") {
            let _ = write!(
                text,
                " - {} to follow",
                crate::keybindings::format_key_text(&key)
            );
        }
        vec![self.theme.fg(
            ThemeColor::Dim,
            crate::width::truncate_to_width(&text, width, ""),
        )]
    }
}

#[path = "viewport_select.rs"]
mod select;

pub use select::SelectionKey;

#[cfg(test)]
#[path = "viewport_tests.rs"]
mod tests;
