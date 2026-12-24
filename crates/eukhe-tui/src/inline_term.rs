use std::borrow::Cow;
use std::io::{self, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use eukhe_bend::wire::WireError;
use eukhe_bend::Entry;

use crate::vt::{Pos, Vt, VtRow};
use crate::Line;

static LIVE_ROWS_BELOW_CURSOR: AtomicUsize = AtomicUsize::new(NO_LIVE_AREA);
const NO_LIVE_AREA: usize = usize::MAX;

static REJECTION: Mutex<Option<Rejection>> = Mutex::new(None);

type RejectionLog = Box<dyn Fn(&str) + Send>;
static REJECTION_LOG: Mutex<Option<RejectionLog>> = Mutex::new(None);

pub(crate) fn log_rejections_with(log: RejectionLog) {
  *REJECTION_LOG.lock().unwrap_or_else(PoisonError::into_inner) = Some(log);
}

fn log_rejection(message: &str) {
  if let Some(log) = REJECTION_LOG
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .as_ref()
  {
    log(message);
  }
}

fn keep_rejection(rejection: &Rejection) {
  *REJECTION.lock().unwrap_or_else(PoisonError::into_inner) = Some(rejection.clone());
}

fn report(rejection: &Rejection) {
  log_rejection(&rejection.message);
  keep_rejection(rejection);
}

pub(crate) fn park_below_live(out: &mut impl Write) {
  let below = LIVE_ROWS_BELOW_CURSOR.swap(NO_LIVE_AREA, Ordering::SeqCst);
  if below == NO_LIVE_AREA {
    return;
  }
  let move_down = if below > 0 {
    format!("\x1b[{below}B\r\n")
  } else {
    "\r\n".to_string()
  };
  let _ = out.write_all(move_down.as_bytes());
}

pub(crate) fn forget_live_area() {
  LIVE_ROWS_BELOW_CURSOR.store(NO_LIVE_AREA, Ordering::SeqCst);
}

pub(crate) fn take_rejection() -> Option<Rejection> {
  REJECTION
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .take()
}

const PAINT_BEGIN: &str = "\x1b[?25l\x1b[?2026h\x1b[?7l";
const ERASE_LINE: &str = "\x1b[2K";
const PAINT_END: &str = "\x1b[?7h\x1b[?2026l";
const OSC8_CLOSE: &str = "\x1b]8;;\x1b\\";
const OSC8_OPEN_PREFIX: &str = "\x1b]8;;";
const AUTOWRAP_ON: &str = "\x1b[?7h";
const AUTOWRAP_OFF: &str = "\x1b[?7l";
const EXCERPT_CHARS: usize = 40;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Row {
  text: String,
  joins_above: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveCursor {
  pub row: usize,
  pub col: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct InlineFrame<'a> {
  pub history: &'a [Line],
  pub live: &'a [Line],
  pub cursor: Option<LiveCursor>,
}

#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Painted {
  Unchanged,
  Drawn,
  Redrawn,
  Resynced,
  Rejected(Rejection),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejection {
  pub message: String,
}

impl std::fmt::Display for Rejection {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.message)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Check {
  Pass,
  Fail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Redraw {
  Diff,
  Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Attempt {
  Full,
  Fresh,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Painting<F> {
  Shown { frame: F, redraw: Redraw },
  Fresh { frame: F },
  Kept { frame: F },
}

enum PaintStep<F> {
  Run(Attempt),
  Paint(Painting<F>),
}

pub(crate) fn paint_decision<F>(
  frame: F,
  first: Check,
  mut attempt: impl FnMut(Attempt) -> (F, Check),
) -> Painting<F> {
  let mut frames = vec![frame];
  let mut checks = [first; 3];
  let mut attempts = [Attempt::Full, Attempt::Fresh].into_iter();
  loop {
    let next = attempts.next();
    let built = frames.len();
    let step = eukhe_bend::decide(
      Entry::Screen,
      |writer| {
        writer.tag(3).count(built);
        for check in &checks[..built] {
          writer.bool(*check == Check::Pass);
        }
      },
      |reader| {
        let step = reader.tag_of(4, "a paint step")?;
        let mut take_frame = || {
          reader
            .tag_of(built as u32, "a frame built")
            .map(|index| frames.swap_remove(index as usize))
        };
        Ok(match step {
          0 => PaintStep::Run(next.ok_or(WireError::Malformed {
            at: 0,
            expected: "a paint after the third check",
          })?),
          1 => {
            let frame = take_frame()?;
            let redraw = if reader.bool()? {
              Redraw::Full
            } else {
              Redraw::Diff
            };
            PaintStep::Paint(Painting::Shown { frame, redraw })
          }
          2 => PaintStep::Paint(Painting::Fresh {
            frame: take_frame()?,
          }),
          3..=u32::MAX => PaintStep::Paint(Painting::Kept {
            frame: take_frame()?,
          }),
        })
      },
    );
    match step {
      PaintStep::Run(next) => {
        let (redrawn, check) = attempt(next);
        frames.push(redrawn);
        checks[built] = check;
      }
      PaintStep::Paint(painting) => return painting,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
  Written,
  Reflowed,
}

struct Candidate {
  bytes: String,
  screen: Vt,
  failure: Option<String>,
}

impl Candidate {
  fn check(&self) -> Check {
    match self.failure {
      None => Check::Pass,
      Some(_) => Check::Fail,
    }
  }
}

#[derive(Debug)]
#[cfg_attr(test, derive(Clone))]
pub struct InlineTerminal {
  live: Vec<Row>,
  cursor_row: usize,
  width: usize,
  height: usize,
  cursor_visible: bool,
  shown_cursor: Option<LiveCursor>,
  shadow: Vt,
  top: usize,
  layout: Layout,
  pending_history: Vec<Line>,
  rejected_in_a_row: usize,
}

fn dimension(value: u16) -> usize {
  usize::from(value.max(1))
}

impl InlineTerminal {
  #[must_use]
  pub fn new(width: u16, height: u16) -> Self {
    let width = dimension(width);
    let height = dimension(height);
    InlineTerminal {
      live: Vec::new(),
      cursor_row: 0,
      width,
      height,
      cursor_visible: true,
      shown_cursor: None,
      shadow: Vt::new(width, height),
      top: 0,
      layout: Layout::Written,
      pending_history: Vec::new(),
      rejected_in_a_row: 0,
    }
  }

  pub fn set_cursor_visible(&mut self, visible: bool) {
    self.cursor_visible = visible;
  }

  pub fn set_width(&mut self, width: u16) {
    self.resize(dimension(width), self.height);
  }

  pub fn set_height(&mut self, height: u16) {
    self.resize(self.width, dimension(height));
  }

  fn resize(&mut self, width: usize, height: usize) {
    if (width, height) == (self.width, self.height) {
      return;
    }
    let last = self.top + self.live.len().saturating_sub(1);
    let last_col = self
      .shadow
      .row_at(last)
      .map_or(0, |row| row.cell_count().saturating_sub(1));
    let mut marks = [
      Pos {
        row: self.top,
        col: 0,
      },
      Pos {
        row: last,
        col: last_col,
      },
    ];
    self.shadow.resize_marked(width, height, &mut marks);
    let dropped = self.shadow.scrollback_len();
    self.shadow.forget_scrollback();
    let [top, bottom] = marks.map(|mark| mark.row.saturating_sub(dropped));
    if width != self.width || marks[0].row < dropped {
      if !self.live.is_empty() {
        self.live.clear();
        self
          .live
          .resize_with(bottom.saturating_sub(top) + 1, Row::default);
      }
      self.layout = Layout::Reflowed;
    }
    self.top = top;
    self.cursor_row = self.shadow.cursor().row.saturating_sub(top);
    self.width = width;
    self.height = height;
  }

  /// # Errors
  pub fn paint(&mut self, out: &mut impl Write, frame: InlineFrame<'_>) -> io::Result<Painted> {
    let skip = frame.live.len().saturating_sub(self.height);
    let live = &frame.live[skip..];
    let cursor = frame.cursor.and_then(|c| {
      c.row
        .checked_sub(skip)
        .map(|row| LiveCursor { row, col: c.col })
    });
    let encoded = encode_rows(live);
    let history_lines: Cow<'_, [Line]> = if self.pending_history.is_empty() {
      Cow::Borrowed(frame.history)
    } else {
      let mut lines = std::mem::take(&mut self.pending_history);
      lines.extend_from_slice(frame.history);
      Cow::Owned(lines)
    };
    if history_lines.is_empty()
      && self.layout == Layout::Written
      && encoded == self.live
      && cursor == self.shown_cursor
    {
      return Ok(Painted::Unchanged);
    }
    let caret = cursor.filter(|c| c.row < encoded.len());
    let history = encode_rows(&history_lines);
    let old_live = std::mem::take(&mut self.live);
    let old_cursor_row = self.cursor_row;
    let first = match self.layout {
      Layout::Written => {
        let bytes = self.frame_bytes(Redraw::Diff, &old_live, &history, encoded, caret);
        self.check(bytes, &old_live, &history, caret)
      }
      Layout::Reflowed => {
        self.live = encoded;
        Candidate {
          bytes: String::new(),
          screen: Vt::new(1, 1),
          failure: Some("the width changed".to_string()),
        }
      }
    };
    let first_check = first.check();
    let mut full_failure = String::new();
    let mut fresh_failure = String::new();
    let redraw = |term: &mut Self| {
      term.cursor_row = term.shadow.cursor().row.saturating_sub(term.top);
      let encoded = std::mem::take(&mut term.live);
      let bytes = term.frame_bytes(Redraw::Full, &[], &history, encoded, caret);
      term.check(bytes, &[], &history, caret)
    };
    let painting = paint_decision(first, first_check, |attempt| match attempt {
      Attempt::Full => {
        let mut full = redraw(self);
        let check = full.check();
        full_failure = full.failure.take().unwrap_or_default();
        (full, check)
      }
      Attempt::Fresh => {
        let shadow = std::mem::replace(&mut self.shadow, Vt::new(self.width, self.height));
        let top = std::mem::replace(&mut self.top, 0);
        let mut fresh = redraw(self);
        let check = fresh.check();
        match fresh.failure.take() {
          None => {
            let body = &fresh.bytes[PAINT_BEGIN.len()..];
            fresh.bytes = format!(
              "{PAINT_BEGIN}\x1b[{};1H{}\x1b[H{body}",
              self.height,
              "\n".repeat(self.height)
            );
          }
          Some(failure) => {
            fresh_failure = failure;
            self.shadow = shadow;
            self.top = top;
          }
        }
        (fresh, check)
      }
    });
    let (frame, painted) = match painting {
      Painting::Shown {
        frame,
        redraw: Redraw::Diff,
      } => (frame, Painted::Drawn),
      Painting::Shown {
        frame,
        redraw: Redraw::Full,
      } => (frame, Painted::Redrawn),
      Painting::Fresh { frame } => (frame, Painted::Resynced),
      Painting::Kept { frame } => {
        self.live = old_live;
        self.cursor_row = old_cursor_row;
        self.pending_history = history_lines.into_owned();
        self.rejected_in_a_row += 1;
        let rejection = Rejection {
          message: format!(
            "frame not shown: {}; full redraw: {full_failure}; fresh redraw: {fresh_failure}",
            frame.failure.unwrap_or_default()
          ),
        };
        if self.rejected_in_a_row.is_power_of_two() {
          log_rejection(&format!(
            "{} ({} in a row)",
            rejection.message, self.rejected_in_a_row
          ));
        }
        keep_rejection(&rejection);
        return Ok(Painted::Rejected(rejection));
      }
    };
    self.show(out, frame, history.len(), cursor)?;
    Ok(painted)
  }

  fn show(
    &mut self,
    out: &mut impl Write,
    frame: Candidate,
    history_rows: usize,
    cursor: Option<LiveCursor>,
  ) -> io::Result<()> {
    self.shadow = frame.screen;
    let dropped = self.shadow.scrollback_len();
    self.shadow.forget_scrollback();
    self.top = (self.top + history_rows).saturating_sub(dropped);
    self.shown_cursor = cursor;
    self.rejected_in_a_row = 0;
    self.layout = Layout::Written;
    self.publish_rows_below_cursor();
    out.write_all(frame.bytes.as_bytes())?;
    out.flush()
  }

  fn frame_bytes(
    &mut self,
    redraw: Redraw,
    old: &[Row],
    history: &[Row],
    encoded: Vec<Row>,
    cursor: Option<LiveCursor>,
  ) -> String {
    let mut buf = String::from(PAINT_BEGIN);
    match redraw {
      Redraw::Diff if history.is_empty() => self.diff_live(&mut buf, old, encoded),
      Redraw::Diff | Redraw::Full => {
        self.erase_live(&mut buf);
        if !history.is_empty() {
          push_fresh_rows(&mut buf, history);
          buf.push_str("\r\n");
        }
        push_fresh_rows(&mut buf, &encoded);
        self.cursor_row = encoded.len().saturating_sub(1);
        self.live = encoded;
      }
    }
    self.place_cursor(&mut buf, cursor);
    buf.push_str(PAINT_END);
    buf
  }

  fn check(
    &self,
    bytes: String,
    old: &[Row],
    history: &[Row],
    cursor: Option<LiveCursor>,
  ) -> Candidate {
    let mut screen = self.shadow.clone();
    screen.feed(&bytes);
    let failure = self.check_screen(&screen, old, history, cursor).err();
    Candidate {
      bytes,
      screen,
      failure,
    }
  }

  fn check_screen(
    &self,
    screen: &Vt,
    old: &[Row],
    history: &[Row],
    cursor: Option<LiveCursor>,
  ) -> Result<(), String> {
    let top = self.top + history.len();
    for at in 0..self.top {
      if !screen.shares_row(at, &self.shadow, at) && screen.row_at(at) != self.shadow.row_at(at) {
        return Err(format!(
          "row {} above the live area shows {:?}, expected {:?}",
          self.top - at,
          excerpt(screen.row_at(at)),
          excerpt(self.shadow.row_at(at))
        ));
      }
    }
    if !history.is_empty() {
      let mut from = history.len().saturating_sub(self.height);
      while from > 0 && history[from].joins_above {
        from -= 1;
      }
      check_fresh(
        self.width,
        screen,
        self.top,
        "history",
        from,
        &history[from..],
      )?;
    }
    for (start, block) in blocks(&self.live) {
      let mut range = start..start + block.len();
      let rewritten = old.get(range.clone()) != Some(block)
        || range.any(|at| !screen.shares_row(top + at, &self.shadow, self.top + at));
      if rewritten {
        check_fresh(self.width, screen, top, "live", start, block)?;
      }
    }
    let below = top + self.live.len();
    for at in below..screen.rows_len() {
      let got = screen.row_at(at);
      if got.is_some_and(|row| *row != VtRow::default()) {
        return Err(format!(
          "row {} below the live area shows {:?}",
          at - below,
          excerpt(got)
        ));
      }
    }
    let got = screen.cursor();
    let row = top + self.cursor_row;
    let placed = cursor.map(|c| c.col.min(self.width - 1));
    let col_differs = placed.is_some_and(|col| col != got.col);
    if got.row != row || col_differs {
      return Err(format!(
        "the cursor is on row {} col {}, expected row {row}{}",
        got.row,
        got.col,
        placed.map_or_default(|col| format!(" col {col}"))
      ));
    }
    Ok(())
  }

  fn publish_rows_below_cursor(&self) {
    let below = if self.live.is_empty() {
      NO_LIVE_AREA
    } else {
      self
        .live
        .len()
        .saturating_sub(1)
        .saturating_sub(self.cursor_row)
    };
    LIVE_ROWS_BELOW_CURSOR.store(below, Ordering::SeqCst);
  }

  /// # Errors
  pub fn clear_live(&mut self, out: &mut impl Write) -> io::Result<()> {
    let mut buf = String::new();
    self.erase_live(&mut buf);
    self.shadow.feed(&buf);
    self.finish_live(out, &buf)
  }

  /// # Errors
  pub fn release(&mut self, out: &mut impl Write) -> io::Result<()> {
    if !self.pending_history.is_empty() {
      report(&Rejection {
        message: format!(
          "{} history rows of rejected frames are not on screen yet; the next frame writes them",
          self.pending_history.len()
        ),
      });
    }
    let mut buf = String::new();
    if !self.live.is_empty() {
      let last = self.live.len() - 1;
      self.move_to(&mut buf, last);
      buf.push_str("\r\n");
    }
    buf.push_str("\x1b[?25h");
    self.shadow.feed(&buf);
    self.shadow.forget_scrollback();
    self.top = self.shadow.cursor().row;
    self.finish_live(out, &buf)
  }

  fn finish_live(&mut self, out: &mut impl Write, buf: &str) -> io::Result<()> {
    self.live.clear();
    self.shown_cursor = None;
    self.cursor_row = 0;
    self.layout = Layout::Written;
    self.publish_rows_below_cursor();
    out.write_all(buf.as_bytes())?;
    out.flush()
  }

  fn diff_live(&mut self, buf: &mut String, old: &[Row], encoded: Vec<Row>) {
    let mut on_screen = old.len().max(1);
    for (start, block) in blocks(&encoded) {
      if old.get(start..start + block.len()) != Some(block) {
        self.write_block(buf, block, start, &mut on_screen);
      }
    }
    if encoded.len() < old.len() {
      if encoded.is_empty() {
        self.move_to(buf, 0);
        buf.push_str("\x1b[J");
      } else {
        let last = encoded.len() - 1;
        self.move_to(buf, last);
        buf.push_str("\x1b[1B\r\x1b[J\x1b[1A");
      }
    }
    self.live = encoded;
  }

  fn write_block(&mut self, buf: &mut String, block: &[Row], start: usize, on_screen: &mut usize) {
    for row in start..start + block.len() {
      self.reach(buf, row, on_screen);
      buf.push_str(ERASE_LINE);
    }
    if block.len() > 1 {
      self.move_to(buf, start);
    }
    push_block(buf, block);
    self.cursor_row = start + block.len() - 1;
  }

  fn reach(&mut self, buf: &mut String, row: usize, on_screen: &mut usize) {
    if row < *on_screen {
      self.move_to(buf, row);
    } else {
      self.move_to(buf, *on_screen - 1);
      buf.push('\n');
      self.cursor_row = row;
      *on_screen = row + 1;
    }
  }

  fn erase_live(&mut self, buf: &mut String) {
    self.move_to(buf, 0);
    buf.push_str("\x1b[J");
  }

  fn move_to(&mut self, buf: &mut String, row: usize) {
    use std::fmt::Write as _;
    if row < self.cursor_row {
      let _ = write!(buf, "\x1b[{}A", self.cursor_row - row);
    } else if row > self.cursor_row {
      let _ = write!(buf, "\x1b[{}B", row - self.cursor_row);
    }
    buf.push('\r');
    self.cursor_row = row;
  }

  fn place_cursor(&mut self, buf: &mut String, cursor: Option<LiveCursor>) {
    use std::fmt::Write as _;
    if let Some(c) = cursor {
      self.move_to(buf, c.row);
      if c.col > 0 {
        let _ = write!(buf, "\x1b[{}C", c.col);
      }
      if self.cursor_visible {
        buf.push_str("\x1b[?25h");
      }
    }
  }
}

fn encode_rows(rows: &[Line]) -> Vec<Row> {
  let mut in_block = false;
  rows
    .iter()
    .map(|row| {
      use crate::soft_wrap::RowWrap;
      let (joins_above, continues) = match crate::soft_wrap::row_wrap(row) {
        RowWrap::Single => (false, false),
        RowWrap::Head => (false, true),
        RowWrap::Continuation => (in_block, true),
      };
      in_block = continues;
      Row {
        text: encode_row(crate::soft_wrap::content(row)),
        joins_above,
      }
    })
    .collect()
}

fn blocks(rows: &[Row]) -> impl Iterator<Item = (usize, &[Row])> {
  let mut start = 0;
  rows.chunk_by(|_, next| next.joins_above).map(move |block| {
    let first = start;
    start += block.len();
    (first, block)
  })
}

fn push_block(buf: &mut String, block: &[Row]) {
  if let [row] = block {
    buf.push_str(&row.text);
  } else {
    buf.push_str(AUTOWRAP_ON);
    for row in block {
      buf.push_str(&row.text);
    }
    buf.push_str(AUTOWRAP_OFF);
  }
}

fn push_fresh_rows(buf: &mut String, rows: &[Row]) {
  for (start, block) in blocks(rows) {
    if start > 0 {
      buf.push_str("\r\n");
    }
    buf.push_str(ERASE_LINE);
    push_block(buf, block);
  }
}

fn encode_row(row: &[crate::Span]) -> String {
  let raw: String = row.iter().map(|span| span.content.as_str()).collect();
  if crate::terminal_image::is_image_line(&raw) {
    return raw;
  }
  let clean = matches!(cells_only(&raw), std::borrow::Cow::Borrowed(_))
    && matches!(
      crate::width::normalize_terminal_output(&raw),
      std::borrow::Cow::Borrowed(_)
    );
  let (mut out, raw) = if clean {
    (crate::ansi::line_to_ansi(row), raw)
  } else {
    let row: Vec<crate::Span> = row
      .iter()
      .map(|span| {
        let text = cells_only(&span.content);
        let text = crate::width::normalize_terminal_output(&text).into_owned();
        crate::Span::styled(text, span.style)
      })
      .collect();
    let raw = row.iter().map(|span| span.content.as_str()).collect();
    (crate::ansi::line_to_ansi(&row), raw)
  };
  if link_left_open(&raw) {
    out.push_str(OSC8_CLOSE);
  }
  out
}

fn cells_only(text: &str) -> std::borrow::Cow<'_, str> {
  let keeps = |c: char| c == '\t' || !c.is_control();
  if text.chars().all(keeps) {
    return std::borrow::Cow::Borrowed(text);
  }
  let mut out = String::with_capacity(text.len());
  let mut rest = text;
  while let Some(c) = rest.chars().next() {
    if let Some(len) = crate::width::escape_len(rest) {
      let sequence = &rest[..len];
      let sgr = sequence.starts_with("\x1b[") && sequence.ends_with('m');
      if sgr || sequence.starts_with(OSC8_OPEN_PREFIX) {
        out.push_str(sequence);
      }
      rest = &rest[len..];
      continue;
    }
    if keeps(c) {
      out.push(c);
    }
    rest = &rest[c.len_utf8()..];
  }
  std::borrow::Cow::Owned(out)
}

fn link_left_open(text: &str) -> bool {
  text.rfind(OSC8_OPEN_PREFIX).is_some_and(|at| {
    let rest = &text[at + OSC8_OPEN_PREFIX.len()..];
    !(rest.starts_with('\x1b') || rest.starts_with('\x07'))
  })
}

fn check_fresh(
  width: usize,
  screen: &Vt,
  top: usize,
  area: &str,
  start: usize,
  rows: &[Row],
) -> Result<(), String> {
  let mut reference = Vt::new(width, rows.len());
  let mut buf = String::from(PAINT_BEGIN);
  push_fresh_rows(&mut buf, rows);
  reference.feed(&buf);
  for offset in 0..rows.len() {
    let at = start + offset;
    let (got, want) = (screen.row_at(top + at), reference.row_at(offset));
    if got != want {
      return Err(format!(
        "{area} row {at} shows {:?}, expected {:?}",
        excerpt(got),
        excerpt(want)
      ));
    }
  }
  Ok(())
}

fn excerpt(row: Option<&VtRow>) -> String {
  row
    .map_or_default(VtRow::text)
    .chars()
    .take(EXCERPT_CHARS)
    .collect()
}

#[cfg(test)]
pub(crate) fn live_area_lock() -> std::sync::MutexGuard<'static, ()> {
  static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
  LOCK
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::Span;

  fn rows(texts: &[&str]) -> Vec<Line> {
    texts
      .iter()
      .map(|t| vec![Span::raw((*t).to_string())])
      .collect()
  }
  #[test]
  fn painted_frames_carry_no_unterminated_sequence() {
    let _global = live_area_lock();
    let mut term = InlineTerminal::new(40, 6);
    let mut link: Line = vec![Span::raw("see ")];
    link.push(Span::raw(format!(
      "{}page{}",
      crate::hyperlinks::osc8_open("https://x.example"),
      OSC8_CLOSE
    )));
    let mut marked: Line = vec![Span::raw("\x1b[9 tail ")];
    crate::osc133::mark_start(&mut marked);
    let live = vec![link, marked, rows(&["plain"])[0].clone()];
    let mut out = Vec::new();
    let painted = term
      .paint(
        &mut out,
        InlineFrame {
          history: &[],
          live: &live,
          cursor: None,
        },
      )
      .unwrap();
    assert_eq!(painted, Painted::Drawn);
    let bytes = String::from_utf8(out).unwrap();
    let mut rest = bytes.as_str();
    while let Some(at) = rest.find('\x1b') {
      let len = crate::width::escape_len(&rest[at..])
        .unwrap_or_else(|| panic!("unterminated sequence at {at:?} in {bytes:?}"));
      rest = &rest[at + len..];
    }
  }

  #[test]
  fn painted_frames_carry_no_zone_markers() {
    let _global = live_area_lock();
    let mut term = InlineTerminal::new(40, 6);
    let mut first: Line = vec![Span::raw("> hi")];
    crate::osc133::mark_start(&mut first);
    let mut last: Line = vec![Span::raw("done")];
    crate::osc133::mark_end(&mut last);
    let mut out = Vec::new();
    let painted = term
      .paint(
        &mut out,
        InlineFrame {
          history: &[first],
          live: &[last],
          cursor: None,
        },
      )
      .unwrap();
    assert_eq!(painted, Painted::Drawn);
    let bytes = String::from_utf8(out).unwrap();
    assert!(!bytes.contains("\x1b]133"), "{bytes:?}");
  }

  #[test]
  fn rows_expand_tabs_at_paint() {
    let row = vec![
      Span::raw("a\tb"),
      Span::styled(
        "\tc",
        crate::style::Style::new().add_modifier(crate::style::Modifier::BOLD),
      ),
    ];
    assert_eq!(encode_row(&row), "a   b\x1b[1m   c\x1b[0m");
  }

  fn paint(term: &mut InlineTerminal, screen: &mut Vt, history: &[&str], live: &[&str]) {
    paint_lines(term, screen, &rows(history), &rows(live));
  }

  fn paint_lines(term: &mut InlineTerminal, screen: &mut Vt, history: &[Line], live: &[Line]) {
    let painted = paint_frame(term, screen, history, live, None);
    assert_eq!(painted, Painted::Drawn);
  }

  fn paint_frame(
    term: &mut InlineTerminal,
    screen: &mut Vt,
    history: &[Line],
    live: &[Line],
    cursor: Option<LiveCursor>,
  ) -> Painted {
    let mut out = Vec::new();
    let painted = term
      .paint(
        &mut out,
        InlineFrame {
          history,
          live,
          cursor,
        },
      )
      .unwrap();
    screen.feed(&String::from_utf8(out).unwrap());
    painted
  }

  fn block_then(text: &str, width: usize, after: &[&str]) -> Vec<Line> {
    let mut lines = crate::soft_wrap::rows(" ", text, crate::style::Style::default(), width);
    lines.extend(rows(after));
    lines
  }

  const LINK: &str = "https://x.example/authorize?code=true&client_id=abc&state=xyz";

  #[test]
  fn a_soft_wrapped_block_reads_as_one_logical_line() {
    let _global = live_area_lock();
    let mut term = InlineTerminal::new(20, 8);
    let mut screen = Vt::new(20, 8);
    let live = block_then(LINK, 20, &["", "> |"]);
    paint_lines(&mut term, &mut screen, &[], &live);
    assert_eq!(
      screen.all(),
      [
        " https://x.example/a",
        "uthorize?code=true&c",
        "lient_id=abc&state=x",
        "yz",
        "",
        "> |"
      ]
    );
    assert_eq!(
      screen.logical(),
      [format!(" {LINK}"), String::new(), "> |".to_string()]
    );
  }

  #[test]
  fn a_changed_block_is_rewritten_whole_in_place() {
    let _global = live_area_lock();
    let mut term = InlineTerminal::new(20, 8);
    let mut screen = Vt::new(20, 8);
    paint_lines(&mut term, &mut screen, &[], &block_then(LINK, 20, &["> |"]));
    let other = LINK.replace("xyz", "q");
    paint_lines(
      &mut term,
      &mut screen,
      &[],
      &block_then(&other, 20, &["> a"]),
    );
    paint(&mut term, &mut screen, &[], &["top", "> b"]);
    assert_eq!(screen.all(), ["top", "> b"]);
    paint_lines(
      &mut term,
      &mut screen,
      &[],
      &block_then(&other, 20, &["> c"]),
    );
    assert_eq!(screen.logical(), [format!(" {other}"), "> c".to_string()]);
  }

  #[test]
  fn a_block_appended_at_the_bottom_keeps_the_row_count_exact() {
    let _global = live_area_lock();
    let mut term = InlineTerminal::new(20, 6);
    let mut screen = Vt::new(20, 6);
    screen.feed("x\r\ny\r\nz\r\n");
    paint(&mut term, &mut screen, &[], &["a", "b", "c"]);
    let mut live = rows(&["a"]);
    live.extend(block_then(LINK, 20, &["> |"]));
    paint_lines(&mut term, &mut screen, &[], &live);
    live.pop();
    live.extend(rows(&["> typed"]));
    paint_lines(&mut term, &mut screen, &[], &live);
    assert_eq!(
      screen.logical(),
      [
        "x".to_string(),
        "y".to_string(),
        "z".to_string(),
        "a".to_string(),
        format!(" {LINK}"),
        "> typed".to_string()
      ]
    );
  }

  #[test]
  fn a_block_in_history_stays_one_logical_line_in_scrollback() {
    let _global = live_area_lock();
    let mut term = InlineTerminal::new(20, 3);
    let mut screen = Vt::new(20, 3);
    paint(&mut term, &mut screen, &[], &["live"]);
    paint_lines(
      &mut term,
      &mut screen,
      &block_then(LINK, 20, &["done"]),
      &rows(&["live"]),
    );
    assert_eq!(
      screen.logical(),
      [format!(" {LINK}"), "done".to_string(), "live".to_string()]
    );
  }

  #[test]
  fn a_clipped_block_starts_at_its_first_shown_row() {
    let _global = live_area_lock();
    let mut term = InlineTerminal::new(20, 3);
    let mut screen = Vt::new(20, 3);
    paint_lines(&mut term, &mut screen, &[], &block_then(LINK, 20, &["> |"]));
    assert_eq!(screen.all(), ["lient_id=abc&state=x", "yz", "> |"]);
    assert_eq!(screen.logical(), ["lient_id=abc&state=xyz", "> |"]);
  }

  #[test]
  fn history_lands_above_the_redrawn_live_area() {
    let _global = live_area_lock();
    let mut term = InlineTerminal::new(40, 6);
    let mut screen = Vt::new(40, 6);
    paint(&mut term, &mut screen, &[], &["thinking", "> |"]);
    paint(&mut term, &mut screen, &[], &["thinking.", "reply", "> |"]);
    paint(&mut term, &mut screen, &["you: hi", "reply"], &["> |"]);
    assert_eq!(screen.all(), ["you: hi", "reply", "> |"]);
  }

  #[test]
  fn a_full_width_last_row_keeps_its_last_cell_below_history() {
    let _global = live_area_lock();
    let mut term = InlineTerminal::new(20, 6);
    let mut screen = Vt::new(20, 6);
    let corner = format!("└{}┘", "─".repeat(18));
    paint(&mut term, &mut screen, &["you: hi"], &["> |", &corner]);
    assert_eq!(screen.all(), ["you: hi", "> |", corner.as_str()]);
  }

  #[test]
  fn a_shrinking_live_area_erases_the_rows_below_it() {
    let _global = live_area_lock();
    let mut term = InlineTerminal::new(40, 6);
    let mut screen = Vt::new(40, 6);
    paint(&mut term, &mut screen, &[], &["a", "b", "c", "d"]);
    paint(&mut term, &mut screen, &[], &["a", "x"]);
    assert_eq!(screen.all(), ["a", "x"]);
  }

  #[test]
  fn history_past_the_screen_height_scrolls_into_scrollback() {
    let _global = live_area_lock();
    let mut term = InlineTerminal::new(40, 3);
    let mut screen = Vt::new(40, 3);
    paint(&mut term, &mut screen, &[], &["live"]);
    paint(
      &mut term,
      &mut screen,
      &["1", "2", "3", "4"],
      &["live", "edit"],
    );
    paint(&mut term, &mut screen, &[], &["live!", "edit"]);
    assert_eq!(screen.all(), ["1", "2", "3", "4", "live!", "edit"]);
  }

  #[test]
  fn a_live_area_taller_than_the_screen_keeps_its_bottom_rows() {
    let _global = live_area_lock();
    let mut term = InlineTerminal::new(40, 2);
    let mut screen = Vt::new(40, 2);
    paint(&mut term, &mut screen, &[], &["a", "b", "c"]);
    paint(&mut term, &mut screen, &[], &["a", "b", "z"]);
    assert_eq!(screen.all(), ["b", "z"]);
  }

  #[test]
  fn release_leaves_the_live_area_as_output_and_starts_below_it() {
    let _global = live_area_lock();
    let mut term = InlineTerminal::new(40, 6);
    let mut screen = Vt::new(40, 6);
    paint(&mut term, &mut screen, &[], &["last frame", "> |"]);
    let mut out = Vec::new();
    term.release(&mut out).unwrap();
    screen.feed(&String::from_utf8(out).unwrap());
    paint(&mut term, &mut screen, &[], &["next"]);
    assert_eq!(screen.all(), ["last frame", "> |", "next"]);
  }

  #[test]
  fn an_open_hyperlink_is_closed_at_the_row_end() {
    let row = vec![Span::raw(format!("{OSC8_OPEN_PREFIX}https://x\x1b\\link"))];
    assert!(encode_row(&row).ends_with(OSC8_CLOSE));
    let closed = vec![Span::raw(format!(
      "{OSC8_OPEN_PREFIX}https://x\x1b\\link{OSC8_CLOSE}"
    ))];
    assert_eq!(encode_row(&closed).matches(OSC8_CLOSE).count(), 1);
  }

  #[test]
  fn a_hidden_cursor_still_moves_to_the_caret() {
    let _global = live_area_lock();
    let mut term = InlineTerminal::new(40, 6);
    term.set_cursor_visible(false);
    let live = rows(&["> hi", "footer"]);
    let mut out = Vec::new();
    let painted = term
      .paint(
        &mut out,
        InlineFrame {
          history: &[],
          live: &live,
          cursor: Some(LiveCursor { row: 0, col: 4 }),
        },
      )
      .unwrap();
    assert_eq!(painted, Painted::Drawn);
    let bytes = String::from_utf8(out).unwrap();
    assert!(
      bytes.ends_with("\x1b[1A\r\x1b[4C\x1b[?7h\x1b[?2026l"),
      "{bytes:?}"
    );
    assert!(!bytes.contains("\x1b[?25h"));
  }

  #[test]
  fn the_crash_park_lands_below_the_last_painted_live_area() {
    let _global = live_area_lock();
    let mut term = InlineTerminal::new(40, 6);
    let mut screen = Vt::new(40, 6);
    let live = rows(&["> hi", "tray", "footer"]);
    let mut out = Vec::new();
    let painted = term
      .paint(
        &mut out,
        InlineFrame {
          history: &[],
          live: &live,
          cursor: Some(LiveCursor { row: 0, col: 4 }),
        },
      )
      .unwrap();
    assert_eq!(painted, Painted::Drawn);
    park_below_live(&mut out);
    screen.feed(&String::from_utf8(out).unwrap());
    screen.feed("$ ");
    assert_eq!(screen.all(), ["> hi", "tray", "footer", "$ "]);
    let mut again = Vec::new();
    park_below_live(&mut again);
    assert!(again.is_empty(), "a second park writes nothing");
  }

  fn editor_box(width: usize, body: &str) -> Vec<Line> {
    let inner = width - 2;
    [
      format!("┌{}┐", "─".repeat(inner)),
      format!("│{body:<inner$}│"),
      format!("└{}┘", "─".repeat(inner)),
    ]
    .into_iter()
    .map(|text| vec![Span::raw(text)])
    .collect()
  }

  fn texts(lines: &[Line]) -> Vec<String> {
    lines
      .iter()
      .map(|line| line.iter().map(|span| span.content.as_str()).collect())
      .collect()
  }

  #[test]
  fn a_resize_keeps_scrollback_and_redraws_only_the_live_area() {
    let _global = live_area_lock();
    for new_width in [30_u16, 50] {
      let mut term = InlineTerminal::new(40, 8);
      let mut screen = Vt::new(40, 8);
      let mut history: Vec<Line> = (1..=12)
        .map(|n| vec![Span::raw(format!("history {n:02} {}", "=".repeat(29)))])
        .collect();
      history.extend(block_then(LINK, 40, &["done"]));
      paint_lines(&mut term, &mut screen, &history, &editor_box(40, "> draft"));
      let before = screen.logical();
      let kept = before[..before.len() - 3].to_vec();

      screen.resize(usize::from(new_width), 8);
      term.set_width(new_width);
      let live = editor_box(usize::from(new_width), "> draft");
      let mut out = Vec::new();
      let painted = term
        .paint(
          &mut out,
          InlineFrame {
            history: &[],
            live: &live,
            cursor: Some(LiveCursor { row: 1, col: 8 }),
          },
        )
        .unwrap();
      assert_eq!(painted, Painted::Redrawn);
      let bytes = String::from_utf8(out).unwrap();
      for gone in ["\x1b[3J", "\x1b[2J", "history", "done", "example"] {
        assert!(!bytes.contains(gone), "{gone:?} in {bytes:?}");
      }
      screen.feed(&bytes);
      assert_eq!(screen.logical(), [kept.clone(), texts(&live)].concat());
      let all = screen.all();
      assert_eq!(all[all.len() - 3..], texts(&live));

      let typed = editor_box(usize::from(new_width), "> draft!");
      let painted = paint_frame(
        &mut term,
        &mut screen,
        &[],
        &typed,
        Some(LiveCursor { row: 1, col: 9 }),
      );
      assert_eq!(painted, Painted::Drawn);
      assert_eq!(screen.logical(), [kept, texts(&typed)].concat());
    }
  }

  #[test]
  fn a_desynced_live_area_is_redrawn_whole() {
    let _global = live_area_lock();
    let mut term = InlineTerminal::new(40, 6);
    let mut screen = Vt::new(40, 6);
    paint(&mut term, &mut screen, &[], &["a", "b", "c"]);
    term.cursor_row = 0;
    let painted = paint_frame(&mut term, &mut screen, &[], &rows(&["a", "B", "C"]), None);
    assert_eq!(painted, Painted::Redrawn);
    assert_eq!(screen.all(), ["a", "B", "C"]);
  }

  #[test]
  fn a_changed_block_the_bytes_never_write_fails_the_check() {
    let _global = live_area_lock();
    let cases = [
      (["a", "b", "c"], r#"live row 1 shows "b", expected "B""#),
      (["a", "", "c"], r#"live row 1 shows "", expected "B""#),
    ];
    for (before, failure) in cases {
      let mut term = InlineTerminal::new(40, 6);
      let mut screen = Vt::new(40, 6);
      paint(&mut term, &mut screen, &[], &before);
      let mut probe = term.clone();
      let old = std::mem::take(&mut probe.live);
      let encoded = encode_rows(&rows(&["a", "B", "c"]));
      let write = format!("{ERASE_LINE}{}", encoded[1].text);
      let bytes = probe.frame_bytes(Redraw::Diff, &old, &[], encoded, None);
      assert!(bytes.contains(&write), "{bytes:?}");
      let dropped = bytes.replacen(&write, "", 1);
      let candidate = probe.check(dropped, &old, &[], None);
      assert_eq!(
        (candidate.failure.as_deref(), candidate.check()),
        (Some(failure), Check::Fail)
      );
    }
  }

  #[test]
  fn a_frame_both_checks_reject_is_not_written_and_its_history_waits() {
    let _global = live_area_lock();
    let _stale = take_rejection();
    let mut term = InlineTerminal::new(40, 6);
    let mut screen = Vt::new(40, 6);
    paint(&mut term, &mut screen, &[], &["> |"]);
    let image = "\x1b[2A\x1b_Ga=T;QUJD\x1b\\";
    let mut out = Vec::new();
    let painted = term
      .paint(
        &mut out,
        InlineFrame {
          history: &rows(&["kept 1"]),
          live: &rows(&[image, "> |"]),
          cursor: None,
        },
      )
      .unwrap();
    let Painted::Rejected(rejection) = painted else {
      panic!("the frame was shown: {painted:?}");
    };
    assert_eq!(take_rejection(), Some(rejection));
    assert_eq!(out.len(), 0);
    paint(&mut term, &mut screen, &["kept 2"], &["> |"]);
    assert_eq!(screen.all(), ["kept 1", "kept 2", "> |"]);
  }

  #[test]
  fn rejections_in_a_row_never_end_the_surface() {
    let _global = live_area_lock();
    let _stale = take_rejection();
    let logged = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = std::sync::Arc::clone(&logged);
    log_rejections_with(Box::new(move |message| {
      sink
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(message.to_string());
    }));
    let image = "\x1b[2A\x1b_Ga=T;QUJD\x1b\\";
    let bad = rows(&[image, "> |"]);
    let reject = |term: &mut InlineTerminal, history: &[&str]| {
      term.paint(
        &mut Vec::new(),
        InlineFrame {
          history: &rows(history),
          live: &bad,
          cursor: None,
        },
      )
    };
    let mut term = InlineTerminal::new(40, 6);
    let mut screen = Vt::new(40, 6);
    paint(&mut term, &mut screen, &[], &["> |"]);
    assert!(matches!(
      reject(&mut term, &["k1", "k2", "k3"]).unwrap(),
      Painted::Rejected(_)
    ));
    logged
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clear();
    term.release(&mut Vec::new()).unwrap();
    assert_eq!(
      take_rejection(),
      Some(Rejection {
        message: "3 history rows of rejected frames are not on screen yet; \
                          the next frame writes them"
          .to_string()
      })
    );
    let mut term = InlineTerminal::new(40, 6);
    let mut screen = Vt::new(40, 6);
    paint(&mut term, &mut screen, &["a1", "a2", "a3"], &["> |"]);
    logged
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clear();
    let mut shown: Vec<String> = ["a1", "a2", "a3"].map(String::from).to_vec();
    for frame in 0..10 {
      let rows: Vec<String> = (1..=3).map(|at| format!("h{frame}.{at}")).collect();
      let rows_ref: Vec<&str> = rows.iter().map(String::as_str).collect();
      assert!(matches!(
        reject(&mut term, &rows_ref).unwrap(),
        Painted::Rejected(_)
      ));
      shown.extend(rows);
    }
    let counts: Vec<String> = logged
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .filter_map(|line| line.rsplit_once(" (").map(|(_, count)| count.to_string()))
      .collect();
    assert_eq!(
      counts,
      ["1 in a row)", "2 in a row)", "4 in a row)", "8 in a row)"]
    );
    paint(&mut term, &mut screen, &[], &["> a"]);
    shown.push("> a".to_string());
    assert_eq!(screen.all(), shown);
    *REJECTION_LOG.lock().unwrap_or_else(PoisonError::into_inner) = None;
  }

  #[test]
  fn paint_decision_builds_each_redraw_only_when_asked() {
    use Check::{Fail, Pass};
    let shown = |frame, redraw| Painting::Shown { frame, redraw };
    let table = [
      ([Pass, Pass, Pass], shown("frame", Redraw::Diff), 0),
      ([Pass, Pass, Fail], shown("frame", Redraw::Diff), 0),
      ([Pass, Fail, Pass], shown("frame", Redraw::Diff), 0),
      ([Pass, Fail, Fail], shown("frame", Redraw::Diff), 0),
      ([Fail, Pass, Pass], shown("full", Redraw::Full), 1),
      ([Fail, Pass, Fail], shown("full", Redraw::Full), 1),
      ([Fail, Fail, Pass], Painting::Fresh { frame: "fresh" }, 2),
      ([Fail, Fail, Fail], Painting::Kept { frame: "frame" }, 2),
    ];
    for ([first, second, third], painting, built) in table {
      let mut ran = Vec::new();
      let got = paint_decision("frame", first, |attempt| {
        ran.push(attempt);
        match attempt {
          Attempt::Full => ("full", second),
          Attempt::Fresh => ("fresh", third),
        }
      });
      assert_eq!(got, painting);
      assert_eq!(ran, [Attempt::Full, Attempt::Fresh][..built]);
    }
  }

  fn styled_row(theme: &crate::theme::Theme, n: usize) -> Line {
    use crate::style::Modifier;
    use crate::theme::ThemeColor;
    const PROSE: &str = "the quick brown fox jumps over the lazy dog while the agent streams ";
    let width = 80 + n * 7 % 41;
    vec![
      theme.fg(ThemeColor::BorderMuted, "│ "),
      Span::raw(
        PROSE
          .chars()
          .cycle()
          .skip(n % 13)
          .take(width - 24)
          .collect::<String>(),
      ),
      Span::styled(
        format!(" `fn row_{:05}()` ", n % 100_000),
        theme
          .fg_style(ThemeColor::Muted)
          .add_modifier(Modifier::BOLD),
      ),
      theme.fg(ThemeColor::Success, "→ ok"),
    ]
  }

  #[test]
  #[ignore = "measurement; prints timings"]
  fn verify_cost_on_a_large_transcript() {
    use std::time::{Duration, Instant};
    let _global = live_area_lock();
    let mut term = InlineTerminal::new(120, 50);
    let mut sink = Vec::new();
    let theme = crate::theme::Theme::builtin("forge", crate::theme::ColorMode::TrueColor);
    let history: Vec<Line> = (0..5_000).map(|n| styled_row(&theme, n)).collect();
    let live_at = |frame: usize| -> Vec<Line> {
      let mut live: Vec<Line> = (0..37).map(|n| styled_row(&theme, 10_000 + n)).collect();
      for (offset, row) in live[34..].iter_mut().enumerate() {
        row.push(Span::raw(format!(" {}", frame * 3 + offset)));
      }
      live.extend(editor_box(120, "> draft"));
      live
    };
    let mut measure = |term: &mut InlineTerminal, history: &[Line], live: &[Line]| {
      let mut probe = term.clone();
      let started = Instant::now();
      let painted = term
        .paint(
          &mut sink,
          InlineFrame {
            history,
            live,
            cursor: None,
          },
        )
        .unwrap();
      let total = started.elapsed();
      assert_eq!(painted, Painted::Drawn);
      let old = std::mem::take(&mut probe.live);
      let encoded_history = encode_rows(history);
      let bytes = probe.frame_bytes(
        Redraw::Diff,
        &old,
        &encoded_history,
        encode_rows(live),
        None,
      );
      let started = Instant::now();
      let candidate = probe.check(bytes, &old, &encoded_history, None);
      let verify = started.elapsed();
      assert_eq!(candidate.failure, None);
      sink.clear();
      (total, verify)
    };
    let (first_total, first_verify) = measure(&mut term, &history, &live_at(0));
    let frames: Vec<(Duration, Duration)> = (1..=300)
      .map(|frame| measure(&mut term, &[], &live_at(frame)))
      .collect();
    let micros = |pick: &dyn Fn(&(Duration, Duration)) -> Duration| {
      let all: Vec<f64> = frames.iter().map(|f| pick(f).as_secs_f64() * 1e6).collect();
      (
        all.iter().sum::<f64>() / all.len() as f64,
        all.iter().copied().fold(0.0, f64::max),
      )
    };
    let with = micros(&|f| f.0);
    let check = micros(&|f| f.1);
    let without = micros(&|f| f.0.saturating_sub(f.1));
    println!(
      "first frame: paint {:.0} us, check {:.0} us",
      first_total.as_secs_f64() * 1e6,
      first_verify.as_secs_f64() * 1e6
    );
    println!("300 frames, mean/max us: paint with check {:.1}/{:.1}, check {:.1}/{:.1}, paint without check {:.1}/{:.1}",
            with.0, with.1, check.0, check.1, without.0, without.1);
  }

  #[test]
  fn control_characters_in_rows_never_move_the_cursor() {
    let _global = live_area_lock();
    let mut term = InlineTerminal::new(40, 6);
    let mut screen = Vt::new(40, 6);
    paint(&mut term, &mut screen, &[], &["> |"]);
    paint(
      &mut term,
      &mut screen,
      &["h\r\ni\u{85}"],
      &["a\rb\nc", "t\u{8}u\u{7}v", "z\x1b[2Kq\x1b[1A\x1b7w", "> |"],
    );
    assert_eq!(screen.all(), ["hi", "abc", "tuv", "zq7w", "> |"]);
  }

  #[test]
  fn frames_that_keep_the_contract_are_always_drawn() {
    use crate::soft_wrap::{content, row_wrap, RowWrap};
    use crate::testing::Rng;
    let _global = live_area_lock();
    let bg = crate::theme::Theme::builtin("forge", crate::theme::ColorMode::TrueColor)
      .bg_style(crate::theme::ThemeBg::UserMessageBg);
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for case in 0..200 {
      let (mut w, mut h) = (rng.range(20, 49) as u16, rng.range(3, 42) as u16);
      let mut term = InlineTerminal::new(w, h);
      let mut log = Vec::new();
      for step in 0..60 {
        match rng.below(20) {
          0 => {
            w = rng.range(20, 49) as u16;
            term.set_width(w);
            log.push(format!("width {w}"));
          }
          1 | 2 => {
            h = rng.range(3, 42) as u16;
            term.set_height(h);
            log.push(format!("height {h}"));
          }
          3 => {
            term.release(&mut Vec::new()).unwrap();
            log.push("release".to_string());
          }
          4 => {
            term.clear_live(&mut Vec::new()).unwrap();
            log.push("clear".to_string());
          }
          _ => {}
        }
        let width = usize::from(w);
        let text = |rng: &mut Rng, i: u64, cols: usize| {
          let text = match rng.below(12) {
            0 => String::new(),
            1 => "x".repeat(width + 7),
            2 => format!("中文{i}字宽"),
            3 => format!("e😀{i}"),
            4 => format!("a\rb\n{i}"),
            5 => format!("c\u{301}d\u{200d}e\u{fe0f}{i}"),
            6 => format!("t\tu\u{8}v\u{7}\u{85}{i}"),
            7 => format!("{}中", "y".repeat(width - 1)),
            8 => format!("z\x1b[2Kq\x1b[1A\x1b7\x1b[{i}"),
            9 => format!("\x1b]8;;http://a\x1b\\link{i}"),
            k => format!("l{k}.{i}"),
          };
          crate::width::truncate_to_width(&text, cols, "")
        };
        let mut history: Vec<Line> = (0..rng.below(4))
          .map(|i| vec![Span::raw(text(&mut rng, i, width))])
          .collect();
        if rng.below(4) == 0 {
          let at = rng.below(history.len() as u64 + 1) as usize;
          history.splice(at..at, block_then(LINK, width, &[]));
        }
        let n = rng.below(u64::from(h) + 6);
        let mut live: Vec<Line> = (0..n)
          .map(|i| {
            if rng.below(3) == 0 {
              let t = text(&mut rng, i, width - 5);
              vec![Span::styled(format!(" {t} "), bg), Span::styled("   ", bg)]
            } else {
              vec![Span::raw(text(&mut rng, i, width))]
            }
          })
          .collect();
        for _ in 0..rng.below(3) {
          let starts: Vec<usize> = (0..=live.len())
            .filter(|&at| {
              live
                .get(at)
                .is_none_or(|row| row_wrap(row) != RowWrap::Continuation)
            })
            .collect();
          let at = starts[rng.below(starts.len() as u64) as usize];
          live.splice(at..at, block_then(LINK, width, &[]));
        }
        let cursor = (n > 0 && rng.below(2) == 0).then(|| LiveCursor {
          row: live.len() - 1,
          col: 2,
        });
        log.push(format!(
          "{w}x{h} history {:?} live {:?} cursor {cursor:?}",
          history
            .iter()
            .map(|row| encode_row(row))
            .collect::<Vec<_>>(),
          live
            .iter()
            .map(|row| (row_wrap(row), encode_row(content(row))))
            .collect::<Vec<_>>()
        ));
        let painted = term
          .paint(
            &mut Vec::new(),
            InlineFrame {
              history: &history,
              live: &live,
              cursor,
            },
          )
          .unwrap();
        assert!(
          matches!(
            painted,
            Painted::Unchanged | Painted::Drawn | Painted::Redrawn
          ),
          "case {case} step {step}: {painted:?}\n{}",
          log.join("\n")
        );
      }
    }
  }
}
