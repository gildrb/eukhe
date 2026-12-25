use super::*;
use crate::keybindings::KeybindingsManager;
use crate::theme::{ColorMode, Theme};

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

fn row_text(line: &Line) -> String {
  line.iter().map(|span| span.content.as_str()).collect()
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
  let mut bindings = crate::keybindings::KeybindingsConfig::new();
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
  assert_eq!(crate::width::str_width(&text), 10, "the columns align");
}

#[test]
fn pane_header_treats_empty_subtitle_as_absent() {
  let theme = theme();
  let missing = pane_header_lines(&theme, 80, "Title", &[], None);
  let empty = pane_header_lines(&theme, 80, "Title", &[], Some(""));
  let missing_text: Vec<String> = missing.iter().map(row_text).collect();
  let empty_text: Vec<String> = empty.iter().map(row_text).collect();
  assert_eq!(empty_text, missing_text);
  let named = pane_header_lines(&theme, 80, "Title", &[], Some("subtitle"));
  assert_eq!(named.len(), missing.len() + 1);
  assert!(named.iter().any(|line| row_text(line).contains("subtitle")));
}

#[test]
fn menu_rows_carry_muted_and_status_trailing() {
  let theme = theme();
  let muted = [
    MenuSegment::muted("current"),
    MenuSegment::muted("provider"),
  ];
  let row = menu_row(&theme, 60, vec![Span::raw("label")], &muted, false);
  let text = row_text(&row);
  // Unselected rows carry the blank marker column.
  assert!(text.starts_with("  "));
  assert!(text.contains("label"));
  assert!(text.ends_with("current - provider"));
  let status = [MenuSegment::themed(ThemeColor::Success, "connected")];
  let row = menu_row(&theme, 60, vec![Span::raw("label")], &status, true);
  let text = row_text(&row);
  assert!(text.starts_with('>'));
  assert!(text.ends_with("connected"));
}

/// The panel's own `>`-marker rows keep the soft selection wash
/// (the operator's 2026-09-26 directive: the panel redesign's
/// selection must be unmistakable), while the shared row painters
/// (`fill_row`/`hug_row`) paint the style their CALLER passes: the
/// activity surfaces (the heartbeats picker, the shell view) pass
/// the ONE shared selection style -- the operator's 2026-09-28
/// consistency rule -- the same one band color the hover paints
/// and the dock's groups and the agents view's rows carry, so
/// every activity surface's selected row reads identically.
#[test]
fn menu_rows_wash_and_the_row_painters_take_the_callers_style() {
  let theme = theme();
  let wash = theme.soft_selection_style().bg.expect("the wash");
  let menu = menu_row(&theme, 40, vec![Span::raw("label")], &[], true);
  assert!(
    menu.iter().all(|span| span.style.bg == Some(wash)),
    "the menu row washes with the soft selection: {menu:?}"
  );
  // The menu wash is unmistakable: its rendered luminance clears
  // the theme's visibility bar over the editor surface.
  let surface = theme
    .bg_color(crate::theme::ThemeBg::UserMessageBg)
    .expect("the editor surface");
  let wash_lum = crate::theme::quantized_luminance(wash).expect("the wash evaluates");
  let surface_lum = crate::theme::quantized_luminance(surface).expect("the surface evaluates");
  assert!(
    (wash_lum - surface_lum).abs() >= crate::theme::SELECTION_MIN_LUMINANCE_DELTA - 1.0,
    "the wash reads off the surface: lum {wash_lum:.2} vs {surface_lum:.2}"
  );
  // The shared row painters paint exactly the style passed: the
  // activity surfaces' selection band (the hover's own color).
  let band = theme.selection_row_style();
  let filled = fill_row(&vec![Span::raw("label")], true, 40, band);
  assert!(
    filled
      .iter()
      .all(|span| span.style.bg == band.bg && span.style.add_modifier == band.add_modifier),
    "the fill row paints the caller's style: {filled:?}"
  );
  let hugged = hug_row(&vec![Span::raw("label")], 6, true, 40, band);
  assert!(
    hugged
      .iter()
      .all(|span| span.style.bg == band.bg && span.style.add_modifier == band.add_modifier),
    "the hug row paints the caller's style: {hugged:?}"
  );
  // Unselected rows keep the surface: no band at all.
  for plain in [
    menu_row(&theme, 40, vec![Span::raw("label")], &[], false),
    fill_row(&vec![Span::raw("label")], false, 40, band),
    hug_row(&vec![Span::raw("label")], 6, false, 40, band),
  ] {
    assert!(
      plain.iter().all(|span| span.style.bg.is_none()),
      "an unselected row carries no band: {plain:?}"
    );
  }
}

/// A theme that computes no selection (a terminal-default
/// `selectedBg`, no RGB on either side) still paints a wash -- the
/// onboarding wash -- so a selected heartbeat/shell row never reads as
/// unselected (Macroscope PR #2908: the `highlight_wash` fallback must
/// survive the shared-wash switch).
#[test]
fn partial_themes_keep_the_onboarding_wash_on_selected_rows() {
  let theme = crate::theme::theme_with_colors(
    &serde_json::json!({ "text": "#f4f4f5" }),
    crate::theme::ColorMode::TrueColor,
  );
  assert_eq!(
    theme.soft_selection_style().bg,
    theme.bg_color(crate::theme::ThemeBg::SelectedBg),
    "the theme computes no selection"
  );
  let fallback = theme.highlight_wash();
  assert_eq!(theme.selection_row_style().bg, Some(fallback));
  for washed in [
    fill_row(
      &vec![Span::raw("label")],
      true,
      40,
      theme.selection_row_style(),
    ),
    hug_row(
      &vec![Span::raw("label")],
      6,
      true,
      40,
      theme.selection_row_style(),
    ),
  ] {
    assert!(
      washed.iter().all(|span| span.style.bg == Some(fallback)),
      "the selected row keeps a wash: {washed:?}"
    );
  }
}

#[test]
fn status_rows_share_the_frame_grammar() {
  let theme = theme();
  assert_eq!(row_text(&scroll_row(&theme, 40, 3, 17)), "  (3/17)");
  assert_eq!(
    row_text(&no_match_row(&theme, 40, "No matching models")),
    "  No matching models"
  );
  let hint = hint_row(&theme, 60, "Enter select - Esc close");
  assert!(row_text(&hint).starts_with(" Enter select"));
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
      crate::width::line_width(&row) <= 6,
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
