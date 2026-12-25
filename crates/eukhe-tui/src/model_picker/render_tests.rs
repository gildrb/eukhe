use super::*;
use crate::theme::ColorMode;

/// On the selected row, the filled squares of a three-level ladder at
/// medium paint the first two rungs of the theme's three-rung effort
/// ramp (the light theme's own colors, not a fixed violet).
#[test]
fn filled_squares_paint_the_theme_effort_ramp() {
  let theme = Theme::builtin("light", ColorMode::TrueColor);
  let ramp: Vec<crate::style::Style> = theme.effort_ramp(3).collect();
  let levels = [
    ModelThinkingLevel::Off,
    ModelThinkingLevel::Low,
    ModelThinkingLevel::Medium,
    ModelThinkingLevel::High,
  ];
  assert_eq!(
    effort_square_spans(&theme, &levels, ModelThinkingLevel::Medium, 3, true),
    vec![
      Span::styled(crate::glyphs::METER_ON, ramp[0]),
      Span::styled(crate::glyphs::METER_ON, ramp[1]),
      theme.fg_span(ThemeColor::Dim, crate::glyphs::METER_OFF),
    ]
  );
}
