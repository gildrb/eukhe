use std::borrow::Cow;
use std::io::{self, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use eukhe_bend::wire::WireError;
use eukhe_bend::Entry;

use crate::terminal::vt::{Pos, Vt, VtRow};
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
  untrusted_graphics: bool,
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
    if self.failure.is_none() {
      Check::Pass
    } else {
      Check::Fail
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
    let failure = if self
      .live
      .iter()
      .chain(history)
      .any(|row| row.untrusted_graphics)
    {
      Some("unexpected graphics in a text row".to_owned())
    } else {
      self.check_screen(&screen, old, history, cursor).err()
    };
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
  let mut image_start = None;
  rows
    .iter()
    .enumerate()
    .map(|(index, row)| {
      use crate::render::soft_wrap::RowWrap;
      use crate::render::style::Modifier;
      if let [span] = row.as_slice() {
        let flags = span.style.add_modifier;
        if flags.contains(Modifier::IMAGE) {
          in_block = false;
          if flags.contains(Modifier::IMAGE_START) {
            image_start = Some(index);
          }
          if !span.content.is_empty() {
            if let Some(first) = image_start.take() {
              let up = index - first;
              let text = if up == 0 {
                span.content.clone()
              } else {
                format!("\x1b[{up}A{}\x1b[{up}B", span.content)
              };
              return Row {
                text,
                ..Row::default()
              };
            }
          }
          return Row::default();
        }
      }
      image_start = None;
      let (joins_above, continues) = match crate::render::soft_wrap::row_wrap(row) {
        RowWrap::Single => (false, false),
        RowWrap::Head => (false, true),
        RowWrap::Continuation => (in_block, true),
      };
      in_block = continues;
      let text = encode_row(crate::render::soft_wrap::content(row));
      let untrusted_graphics = crate::terminal::terminal_image::is_image_line(&text);
      Row {
        text,
        joins_above,
        untrusted_graphics,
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
  if crate::terminal::terminal_image::is_image_line(&raw) {
    return raw;
  }
  let clean = matches!(cells_only(&raw), std::borrow::Cow::Borrowed(_))
    && matches!(
      crate::render::width::normalize_terminal_output(&raw),
      std::borrow::Cow::Borrowed(_)
    );
  let (mut out, raw) = if clean {
    (crate::render::ansi::line_to_ansi(row), raw)
  } else {
    let row: Vec<crate::Span> = row
      .iter()
      .map(|span| {
        let text = cells_only(&span.content);
        let text = crate::render::width::normalize_terminal_output(&text).into_owned();
        crate::Span::styled(text, span.style)
      })
      .collect();
    let raw = row.iter().map(|span| span.content.as_str()).collect();
    (crate::render::ansi::line_to_ansi(&row), raw)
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
    if let Some(len) = crate::render::width::escape_len(rest) {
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
mod tests;
