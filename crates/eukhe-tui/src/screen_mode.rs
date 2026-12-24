use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::inline_term::{InlineFrame, InlineTerminal, LiveCursor};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScreenMode {
  Inline,
  #[default]
  Fullscreen,
}

impl ScreenMode {
  #[must_use]
  pub fn from_fullscreen_setting(fullscreen: bool) -> Self {
    if fullscreen {
      ScreenMode::Fullscreen
    } else {
      ScreenMode::Inline
    }
  }
}

pub(crate) const WHEEL_ROWS: usize = 3;

static ALT_SCREEN_ACTIVE: AtomicBool = AtomicBool::new(false);

const ALT_SCREEN_ON: &str = "\x1b[?1049h";
const ALT_SCREEN_OFF: &str = "\x1b[?1049l";
const MOUSE_ON: &str = "\x1b[?1000h\x1b[?1002h\x1b[?1006h";
const MOUSE_OFF: &str = "\x1b[?1006l\x1b[?1002l\x1b[?1000l";
const CLEAR_HOME: &str = "\x1b[?2026h\x1b[H\x1b[2J";

/// # Errors
pub(crate) fn enter_alt_screen(out: &mut impl Write) -> io::Result<()> {
  let mut buf = String::new();
  if !ALT_SCREEN_ACTIVE.swap(true, Ordering::SeqCst) {
    buf.push_str(ALT_SCREEN_ON);
  }
  buf.push_str(MOUSE_ON);
  crate::inline_term::forget_live_area();
  out.write_all(buf.as_bytes())?;
  out.flush()
}

/// # Errors
pub(crate) fn clear_for_repaint(out: &mut impl Write) -> io::Result<()> {
  out.write_all(CLEAR_HOME.as_bytes())
}

pub(crate) fn leave_alt_screen(out: &mut impl Write) -> bool {
  if !ALT_SCREEN_ACTIVE.swap(false, Ordering::SeqCst) {
    return false;
  }
  crate::inline_term::forget_live_area();
  let _ = out.write_all(format!("{MOUSE_OFF}{ALT_SCREEN_OFF}").as_bytes());
  let _ = out.flush();
  true
}

pub(crate) fn fill_height(rows: &mut Vec<crate::Line>, height: usize) {
  rows.resize_with(height, Vec::new);
}

#[derive(Debug)]
pub(crate) struct SurfaceTerminal {
  term: InlineTerminal,
  mode: ScreenMode,
  ready: bool,
}

impl SurfaceTerminal {
  #[must_use]
  pub(crate) fn new(mode: ScreenMode, width: u16, height: u16) -> Self {
    SurfaceTerminal {
      term: InlineTerminal::new(width, height),
      mode,
      ready: false,
    }
  }

  /// # Errors
  pub(crate) fn paint(
    &mut self,
    out: &mut impl Write,
    mut rows: Vec<crate::Line>,
    cursor: Option<LiveCursor>,
    width: u16,
    height: u16,
  ) -> io::Result<()> {
    match self.mode {
      ScreenMode::Inline => {
        if !self.ready && leave_alt_screen(out) {
          self.term = InlineTerminal::new(width, height);
        }
      }
      ScreenMode::Fullscreen => {
        fill_height(&mut rows, usize::from(height));
        if !self.ready {
          enter_alt_screen(out)?;
          clear_for_repaint(out)?;
          self.term = InlineTerminal::new(width, height);
        }
      }
    }
    self.ready = true;
    self.term.set_width(width);
    self.term.set_height(height);
    let _painted = self.term.paint(
      out,
      InlineFrame {
        history: &[],
        live: &rows,
        cursor,
      },
    )?;
    Ok(())
  }

  /// # Errors
  pub(crate) fn resize(&mut self, out: &mut impl Write, width: u16, height: u16) -> io::Result<()> {
    match self.mode {
      ScreenMode::Inline => {
        self.term.set_width(width);
        self.term.set_height(height);
        self.term.clear_live(out)
      }
      ScreenMode::Fullscreen => {
        self.ready = false;
        Ok(())
      }
    }
  }

  /// # Errors
  pub(crate) fn clear(&mut self, out: &mut impl Write) -> io::Result<()> {
    match self.mode {
      ScreenMode::Inline => self.term.clear_live(out),
      ScreenMode::Fullscreen => Ok(()),
    }
  }
}

pub(crate) fn wheel_scroll(event: crossterm::event::MouseEvent) -> Option<WheelDirection> {
  use crossterm::event::MouseEventKind;
  match event.kind {
    MouseEventKind::ScrollUp => Some(WheelDirection::Up),
    MouseEventKind::ScrollDown => Some(WheelDirection::Down),
    MouseEventKind::Down(_)
    | MouseEventKind::Up(_)
    | MouseEventKind::Drag(_)
    | MouseEventKind::Moved
    | MouseEventKind::ScrollLeft
    | MouseEventKind::ScrollRight => None,
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WheelDirection {
  Up,
  Down,
}

#[cfg(test)]
mod tests {
  use super::*;

  fn rows(texts: &[&str]) -> Vec<crate::Line> {
    texts
      .iter()
      .map(|text| vec![crate::Span::raw(*text)])
      .collect()
  }

  #[test]
  fn fullscreen_surfaces_share_the_alternate_screen_across_a_handoff() {
    let _state = crate::exit_restore::TEST_STATE_LOCK.lock();
    leave_alt_screen(&mut Vec::new());

    let mut out = Vec::new();
    let mut first = SurfaceTerminal::new(ScreenMode::Fullscreen, 40, 6);
    first
      .paint(&mut out, rows(&["agents"]), None, 40, 6)
      .expect("paint");
    first.clear(&mut out).expect("handoff");
    let first_text = String::from_utf8(std::mem::take(&mut out)).expect("utf8");
    assert_eq!(first_text.matches("\x1b[?1049h").count(), 1);
    assert!(first_text.contains("\x1b[?1000h\x1b[?1002h\x1b[?1006h"));
    assert!(!first_text.contains("\x1b[?1003h"));
    assert!(first_text.contains("agents"));
    assert_eq!(first_text.matches("\r\n").count(), 5, "{first_text:?}");
    assert!(!first_text.contains("\x1b[?1049l"));

    let mut second = SurfaceTerminal::new(ScreenMode::Fullscreen, 40, 6);
    second
      .paint(&mut out, rows(&["chat"]), None, 40, 6)
      .expect("paint");
    let second_text = String::from_utf8(std::mem::take(&mut out)).expect("utf8");
    assert!(!second_text.contains("\x1b[?1049"), "{second_text:?}");
    assert!(second_text.contains("\x1b[H\x1b[2J"), "{second_text:?}");

    assert!(leave_alt_screen(&mut out));
    assert_eq!(
      String::from_utf8(out).expect("utf8"),
      "\x1b[?1006l\x1b[?1002l\x1b[?1000l\x1b[?1049l"
    );
    assert!(!leave_alt_screen(&mut Vec::new()));
  }

  #[test]
  fn inline_surfaces_stay_on_the_normal_screen() {
    let _state = crate::exit_restore::TEST_STATE_LOCK.lock();
    leave_alt_screen(&mut Vec::new());
    let mut out = Vec::new();
    let mut surface = SurfaceTerminal::new(ScreenMode::Inline, 40, 6);
    surface
      .paint(&mut out, rows(&["one", "two"]), None, 40, 6)
      .expect("paint");
    let text = String::from_utf8(out).expect("utf8");
    assert!(!text.contains("\x1b[?1049") && !text.contains("\x1b[?1000"));
    assert_eq!(text.matches("\r\n").count(), 1, "{text:?}");
  }
}
