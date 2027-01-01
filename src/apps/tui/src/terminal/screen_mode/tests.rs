use super::*;

fn rows(texts: &[&str]) -> Vec<crate::Line> {
  texts
    .iter()
    .map(|text| vec![crate::Span::raw(*text)])
    .collect()
}

/// A fullscreen surface enters the alternate screen with wheel
/// reporting at its first paint and pads its frame to the full
/// height; the next surface of a handoff keeps the alternate screen
/// (no `?1049l`/`?1049h` flash) and repaints the whole screen; the
/// leave turns reporting off and restores the normal screen.
#[test]
fn fullscreen_surfaces_share_the_alternate_screen_across_a_handoff() {
  let _state = crate::terminal::exit_restore::TEST_STATE_LOCK.lock();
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
  // One row plus five blank ones: five row breaks; the handoff
  // leaves the alternate screen on.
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

/// An inline surface never touches the alternate screen or mouse
/// reporting, and paints only its own rows.
#[test]
fn inline_surfaces_stay_on_the_normal_screen() {
  let _state = crate::terminal::exit_restore::TEST_STATE_LOCK.lock();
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

#[test]
fn fullscreen_resize_repaints_and_clear_keeps_the_alt_screen() {
  let _state = crate::terminal::exit_restore::TEST_STATE_LOCK.lock();
  leave_alt_screen(&mut Vec::new());
  let mut out = Vec::new();
  let mut surface = SurfaceTerminal::new(ScreenMode::Fullscreen, 40, 6);
  surface
    .paint(&mut out, rows(&["agents"]), None, 40, 6)
    .expect("paint");
  let first = String::from_utf8(std::mem::take(&mut out)).expect("utf8");
  assert_eq!(first.matches("\x1b[?1049h").count(), 1);
  assert!(first.contains("\x1b[?2026h\x1b[H\x1b[2J"), "{first:?}");

  surface
    .paint(&mut out, rows(&["agents"]), None, 40, 6)
    .expect("paint");
  let repeated = String::from_utf8(std::mem::take(&mut out)).expect("utf8");
  assert!(!repeated.contains("\x1b[H\x1b[2J"), "{repeated:?}");
  assert!(!repeated.contains("\x1b[?1049h"), "{repeated:?}");

  surface.clear(&mut out).expect("clear");
  assert!(out.is_empty(), "{:?}", String::from_utf8_lossy(&out));

  surface.resize(&mut out, 40, 8).expect("resize");
  assert!(out.is_empty(), "{:?}", String::from_utf8_lossy(&out));

  surface
    .paint(&mut out, rows(&["agents"]), None, 40, 8)
    .expect("paint");
  let resized = String::from_utf8(std::mem::take(&mut out)).expect("utf8");
  assert!(resized.contains("\x1b[?2026h\x1b[H\x1b[2J"), "{resized:?}");
  assert!(!resized.contains("\x1b[?1049h"), "{resized:?}");
  assert_eq!(resized.matches("\r\n").count(), 7, "{resized:?}");
  leave_alt_screen(&mut Vec::new());
}

#[test]
fn inline_surface_leaves_the_alt_screen_once() {
  let _state = crate::terminal::exit_restore::TEST_STATE_LOCK.lock();
  leave_alt_screen(&mut Vec::new());
  enter_alt_screen(&mut Vec::new()).expect("enter");
  let mut surface = SurfaceTerminal::new(ScreenMode::Inline, 40, 6);
  let mut out = Vec::new();
  surface
    .paint(&mut out, rows(&["one"]), None, 40, 6)
    .expect("paint");
  let first = String::from_utf8(out).expect("utf8");
  assert!(first.contains("\x1b[?1049l"), "{first:?}");

  let mut out = Vec::new();
  enter_alt_screen(&mut out).expect("enter");
  surface
    .paint(&mut out, rows(&["two"]), None, 40, 6)
    .expect("paint");
  let second = String::from_utf8(out).expect("utf8");
  assert!(!second.contains("\x1b[?1049l"), "{second:?}");
  leave_alt_screen(&mut Vec::new());
}

#[test]
fn inline_resize_and_clear_touch_only_the_live_area() {
  let _state = crate::terminal::exit_restore::TEST_STATE_LOCK.lock();
  leave_alt_screen(&mut Vec::new());
  let mut surface = SurfaceTerminal::new(ScreenMode::Inline, 40, 6);
  let mut out = Vec::new();
  surface
    .paint(&mut out, rows(&["one", "two"]), None, 40, 6)
    .expect("paint");
  let painted = String::from_utf8(std::mem::take(&mut out)).expect("utf8");
  assert!(!painted.contains("\x1b[?1049") && !painted.contains("\x1b[?1000"));

  surface.resize(&mut out, 30, 5).expect("resize");
  let resized = String::from_utf8(std::mem::take(&mut out)).expect("utf8");
  assert_ne!(resized, "");
  assert!(!resized.contains("\x1b[?1049"));

  surface
    .paint(&mut out, rows(&["one"]), None, 30, 5)
    .expect("paint");
  let _ = std::mem::take(&mut out);
  surface.clear(&mut out).expect("clear");
  let cleared = String::from_utf8(std::mem::take(&mut out)).expect("utf8");
  assert_ne!(cleared, "");
  assert!(!cleared.contains("\x1b[?1049"));
  leave_alt_screen(&mut Vec::new());
}
