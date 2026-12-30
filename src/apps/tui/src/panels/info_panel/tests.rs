use super::*;
use crate::panels::info_commands::ClientSpan;
use crate::preferences::theme::ColorMode;

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

fn kb() -> KeybindingsManager {
  KeybindingsManager::new()
}

/// The frame text with trailing padding trimmed: the content rows
/// pad to the full frame width (the panel surface), so the
/// assertions read the content.
fn plain(rows: &[Line]) -> Vec<String> {
  rows
    .iter()
    .map(|row| {
      row
        .iter()
        .map(|span| span.content.as_str())
        .collect::<String>()
        .trim_end()
        .to_string()
    })
    .collect()
}

fn rows(count: usize) -> Vec<ClientLine> {
  (0..count)
    .map(|index| {
      vec![ClientSpan {
        text: format!("line {index}"),
        color: None,
      }]
    })
    .collect()
}

#[test]
fn frame_grammar_is_the_panel_shape() {
  let mut panel = InfoPanel::new(Some("Context".to_string()), InfoContent::Rows(rows(2)));
  let frame = panel.render(&theme(), 40, &kb(), "  ", 20);
  let text = plain(&frame);
  // Rule, title, blank, content, hint, blank -- the docked-panel
  // grammar, and no rule below the shortcuts hint.
  assert_eq!(text[0], "-".repeat(40));
  assert_eq!(text[1], "  Context");
  assert_eq!(text[2], "");
  assert_eq!(text[3], " line 0");
  assert_eq!(text[4], " line 1");
  assert!(text[5].starts_with(" up/down scroll - Esc close"));
  assert_eq!(text[6], "");
  assert_eq!(text.len(), 7);
}

/// Content that carries its own header row (the `/context`-family
/// builders) opens without a title: the rule alone heads the frame,
/// so the panel never duplicates the content's heading.
#[test]
fn untitled_content_renders_without_a_title_row() {
  let mut rows = rows(2);
  rows.insert(
    0,
    vec![ClientSpan {
      text: "Session Info".to_string(),
      color: None,
    }],
  );
  let mut panel = InfoPanel::new(None, InfoContent::Rows(rows));
  let frame = panel.render(&theme(), 40, &kb(), "  ", 20);
  let text = plain(&frame);
  assert_eq!(text[0], "-".repeat(40));
  assert_eq!(text[1], "");
  assert_eq!(text[2], " Session Info");
  assert_eq!(text[3], " line 0");
  assert_eq!(text[4], " line 1");
  assert!(text[5].starts_with(" up/down scroll"));
  assert_eq!(text.last(), Some(&String::new()));
}

#[test]
fn long_content_windows_with_a_scroll_indicator() {
  let mut panel = InfoPanel::new(Some("Logs".to_string()), InfoContent::Rows(rows(50)));
  let frame = panel.render(&theme(), 40, &kb(), "  ", 20);
  let text = plain(&frame);
  // The window holds viewport - fixed - indicator rows and the
  // indicator rides under the content.
  let content_rows = text.len() - FIXED_FRAME_ROWS_WITH_TITLE - SCROLL_INDICATOR_ROWS;
  assert_eq!(
    content_rows,
    20 - FIXED_FRAME_ROWS_WITH_TITLE - SCROLL_INDICATOR_ROWS
  );
  assert!(text.contains(&"  (1/50)".to_string()), "{text:?}");
  assert_eq!(text[3], " line 0");
}

#[test]
fn the_frame_never_exceeds_its_row_budget() {
  for (title, budget) in [
    (Some("T".to_string()), 1usize),
    (Some("T".to_string()), 2),
    (Some("T".to_string()), 5),
    (Some("T".to_string()), 7),
    (Some("T".to_string()), 8),
    (Some("T".to_string()), 30),
    (None, 4),
    (None, 12),
  ] {
    let mut panel = InfoPanel::new(title, InfoContent::Rows(rows(200)));
    let frame = panel.render(&theme(), 40, &kb(), "  ", budget);
    assert!(
      frame.len() <= budget.max(1),
      "budget {budget}: frame {} rows",
      frame.len()
    );
  }
}

#[test]
fn arrows_page_keys_and_close_keys_drive_the_window() {
  let kb = kb();
  let mut panel = InfoPanel::new(None, InfoContent::Rows(rows(100)));
  panel.render(&theme(), 40, &kb, "  ", 20);
  assert_eq!(panel.handle_key("down", &kb), InfoPanelAction::None);
  assert_eq!(panel.scroll, 1);
  assert_eq!(panel.handle_key("up", &kb), InfoPanelAction::None);
  assert_eq!(panel.handle_key("up", &kb), InfoPanelAction::None);
  // The scroll clamps at the top, never wraps.
  assert_eq!(panel.scroll, 0);
  let page = panel.visible_rows;
  assert_eq!(panel.handle_key("pageDown", &kb), InfoPanelAction::None);
  assert_eq!(panel.scroll, page);
  assert_eq!(panel.handle_key("pageUp", &kb), InfoPanelAction::None);
  assert_eq!(panel.scroll, 0);
  // Down past the end clamps; up from the top stays.
  panel.scroll_by(10_000);
  panel.render(&theme(), 40, &kb, "  ", 20);
  let max_scroll = panel.scroll;
  assert_eq!(panel.handle_key("down", &kb), InfoPanelAction::None);
  assert_eq!(panel.scroll, max_scroll);
  // Every close key dismisses; other keys are consumed.
  assert_eq!(panel.handle_key("escape", &kb), InfoPanelAction::Close);
  assert_eq!(panel.handle_key("ctrl+c", &kb), InfoPanelAction::Close);
  panel.scroll = 0;
  // Home/End jump to the document's bounds (the selection top and
  // bottom bindings, the same vocabulary the agents view uses).
  assert_eq!(panel.handle_key("home", &kb), InfoPanelAction::None);
  assert_eq!(panel.scroll, 0);
  assert_eq!(panel.handle_key("end", &kb), InfoPanelAction::None);
  assert_eq!(panel.scroll, max_scroll);
  // The modal-back key closes like Esc (the pickers' back key);
  // read-only inert keys are consumed, never leaked to the editor.
  assert_eq!(panel.handle_key("left", &kb), InfoPanelAction::Close);
  assert_eq!(panel.handle_key("a", &kb), InfoPanelAction::None);
  assert_eq!(panel.handle_key("enter", &kb), InfoPanelAction::None);
}

#[test]
fn a_relayout_at_a_new_width_rewraps_and_clamps() {
  let long = vec![vec![ClientSpan {
    text: "word ".repeat(20),
    color: None,
  }]];
  let mut panel = InfoPanel::new(None, InfoContent::Rows(long));
  let narrow = panel.render(&theme(), 10, &kb(), "  ", 20);
  let narrow_rows = narrow.len();
  let wide = panel.render(&theme(), 60, &kb(), "  ", 20);
  assert!(wide.len() < narrow_rows, "the wider frame wraps tighter");
  // A scroll held at the narrow layout's end clamps into the new
  // document bounds.
  panel.scroll_by(1000);
  panel.render(&theme(), 60, &kb(), "  ", 20);
  assert!(panel.scroll <= panel.content_rows());
}

/// A terminal resized while the panel is open re-budgets the next
/// frame (Macroscope's finding: a stale open-time budget would
/// front-crop the rule and title away on a shrunk terminal).
#[test]
fn a_resized_terminal_re_budgets_the_open_panel() {
  let mut panel = InfoPanel::new(Some("Context".to_string()), InfoContent::Rows(rows(50)));
  let tall = panel.render(&theme(), 40, &kb(), "  ", 20);
  assert!(tall.len() <= 20, "the open frame fits its budget");
  let short = panel.render(&theme(), 40, &kb(), "  ", 8);
  assert!(
    short.len() <= 8,
    "the shrunk budget re-budgets the frame: {}",
    short.len()
  );
  // The rule and title survive the shrink (no front-crop).
  let text = plain(&short);
  assert_eq!(text[0], "-".repeat(40), "the rule heads the shrunk frame");
  assert_eq!(text[1], "  Context", "the title stays under the rule");
}

#[test]
fn markdown_content_flows_through_the_markdown_seam() {
  let mut panel = InfoPanel::new(
    Some("What's New".to_string()),
    InfoContent::Markdown("# Title\n\nbody words".to_string()),
  );
  let frame = panel.render(&theme(), 40, &kb(), "  ", 20);
  let text = plain(&frame);
  assert!(
    text.iter().any(|row| row.contains("Title")),
    "markdown rendered: {text:?}"
  );
}
