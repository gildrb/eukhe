use super::*;
use crate::theme::{theme_with_colors, ColorMode, ThemeColor};

/// Three colors from a theme: index 1, `#010203` and the terminal
/// default.
fn colors() -> (Color, Color, Color) {
  let theme = theme_with_colors(
    &serde_json::json!({ "error": 1, "success": "#010203" }),
    ColorMode::TrueColor,
  );
  let fg = |slot: ThemeColor| theme.fg_style(slot).fg.expect("a color");
  (
    fg(ThemeColor::Error),
    fg(ThemeColor::Success),
    fg(ThemeColor::Text),
  )
}

#[test]
fn patch_layers_colors_and_adds_modifiers() {
  let (index, rgb, default) = colors();
  let base = Style::new().fg(index).bg(rgb).add_modifier(Modifier::BOLD);
  let over = Style::new().fg(default).add_modifier(Modifier::ITALIC);
  assert_eq!(
    base.patch(over),
    Style {
      fg: Some(default),
      bg: Some(rgb),
      add_modifier: Modifier::BOLD | Modifier::ITALIC,
    }
  );
}

#[test]
fn debug_prints_the_builder_chain() {
  let (index, rgb, default) = colors();
  let style = Style::new()
    .fg(rgb)
    .bg(index)
    .add_modifier(Modifier::CROSSED_OUT | Modifier::BOLD);
  assert_eq!(
    [
      format!("{style:?}"),
      format!("{:?}", Style::new().fg(default))
    ],
    [
      "Style::new().fg(Color::Rgb(1, 2, 3)).bg(Color::Indexed(1)).bold().crossed_out()",
      "Style::new().fg(Color::Reset)"
    ]
  );
}
