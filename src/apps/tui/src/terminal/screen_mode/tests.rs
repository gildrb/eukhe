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
