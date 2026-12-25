use super::*;

fn theme() -> crate::theme::Theme {
  crate::theme::Theme::builtin("forge", crate::theme::ColorMode::Color256)
}

#[test]
fn the_strip_lists_the_tabs_and_marks_the_active_one() {
  let line = strip_row(&theme(), 80, &["General", "Models"], 1);
  let text: String = line.iter().map(|span| span.content.as_str()).collect();
  // Four spaces between tabs (the operator's 2026-09-28 spacing
  // pass; two before).
  assert_eq!(text, "  1 General    2 Models");
  // The active tab renders white bold -- the theme's text color,
  // never the dock's background band (the selection ruling).
  let active = line
    .iter()
    .find(|span| span.content == "Models")
    .expect("the active tab renders");
  assert_eq!(
    active.style,
    theme()
      .fg_style(ThemeColor::Text)
      .add_modifier(crate::style::Modifier::BOLD)
  );
  let inactive = line
    .iter()
    .find(|span| span.content == "General")
    .expect("an inactive tab renders");
  assert_eq!(inactive.style, theme().fg_style(ThemeColor::Muted));
}

#[test]
fn the_strip_truncates_to_the_frame_width() {
  let line = strip_row(&theme(), 12, &["General", "Models", "Display"], 0);
  let text: String = line.iter().map(|span| span.content.as_str()).collect();
  assert!(crate::width::str_width(&text) <= 12);
  assert!(text.contains("General"));
  assert!(!text.contains("Models"));
}
