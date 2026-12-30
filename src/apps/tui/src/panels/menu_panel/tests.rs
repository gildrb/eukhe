use super::*;
use crate::input::keybindings::KeybindingsManager;
use crate::preferences::theme::{ColorMode, Theme};

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

/// The hint segment resolves the bound keys and omits an unbound
/// action entirely -- a hint must never advertise a key the surface
/// does not handle (an empty user binding disables the action).
#[test]
fn key_hint_omits_unbound_actions() {
  let kb = KeybindingsManager::new();
  assert_eq!(
    key_hint(&kb, &["tui.select.confirm"], "select").as_deref(),
    Some("Enter select")
  );
  let mut bindings = crate::input::keybindings::KeybindingsConfig::new();
  bindings.insert("tui.select.cancel".to_string(), Vec::new());
  let unbound = KeybindingsManager::with_user_bindings(&bindings);
  assert_eq!(key_hint(&unbound, &["tui.select.cancel"], "close"), None);
  assert_eq!(
    key_hint(&unbound, &["tui.select.up", "tui.select.down"], "navigate").as_deref(),
    Some("up/down navigate")
  );
}

/// The table cell pads by GRAPHEME width: a multi-codepoint cluster
/// (the family emoji is four scalars but renders one cell-picture)
/// never pads short or overflows its column.
#[test]
fn plain_cell_pads_by_grapheme_width() {
  use unicode_segmentation::UnicodeSegmentation;
  let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}";
  assert_eq!(family.graphemes(true).count(), 1, "one cluster");
  let cell = plain_cell(family, 6);
  // One emoji cell-picture plus five pad columns -- not eight.
  assert_eq!(str_width(&cell), 6, "the cell is exactly the budget");
  let text = format!("{cell}next");
  assert_eq!(
    crate::render::width::str_width(&text),
    10,
    "the columns align"
  );
}

/// Every status row truncates to the frame width: a narrow menu never
/// emits a row wider than its dock (the completion overlay renders
/// the rows straight into the editor dock, so an unclamped `(n/m)`
/// would overwrite the adjacent terminal cells).
#[test]
fn status_rows_never_exceed_the_frame_width() {
  let theme = theme();
  for row in [
    scroll_row(&theme, 6, 1, 482),
    no_match_row(&theme, 6, "No matching commands"),
  ] {
    assert!(
      crate::render::width::line_width(&row) <= 6,
      "the row clamps to the frame width: {row:?}"
    );
  }
}

#[test]
fn trailing_segments_shrink_from_the_front() {
  let segments = [
    MenuSegment::muted("a-long-first-segment"),
    MenuSegment::muted("mid"),
    MenuSegment::muted("end"),
  ];
  assert_eq!(trailing_width(&segments, 12), 3);
  // Wide rows keep every segment.
  assert_eq!(trailing_width(&segments, 60), 32);
}
