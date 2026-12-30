use super::*;
use crate::preferences::theme::{theme_with_colors, ColorMode, ThemeColor};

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
