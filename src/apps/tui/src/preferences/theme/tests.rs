use super::*;

#[test]
fn palette_slots_render_in_the_terminal_color_mode() {
  let palette =
    Palette::builtin("forge", crate::preferences::theme_rules::THEME_RULES).expect("forge");
  let accent = palette.rgb(Token::Accent);
  let theme = Theme::from_palette(&palette, ColorMode::TrueColor);
  assert_eq!(
    theme.fg_style(ThemeColor::Accent).fg,
    Some(Color::rgb(accent))
  );
  assert_eq!(
    theme.bg_style(ThemeBg::ToolPendingBg).bg,
    Some(Color::rgb(palette.rgb(Token::ToolPendingBg)))
  );
  let indexed = Theme::from_palette(&palette, ColorMode::Color256);
  let index = eukhe_bend::rules::color::to256(channels(accent));
  assert_eq!(
    indexed.fg_style(ThemeColor::Accent).fg,
    Some(Color(Paint::Indexed(index)))
  );
}

/// The effort ramp comes from the theme and the ladder's length: the
/// light theme's three rungs run from one step above its `effortLow`
/// (#9e8773) to its `effortHigh` (#7a5a1e), not a fixed color.
#[test]
fn the_effort_ramp_follows_the_theme_and_the_ladder() {
  let light = Theme::builtin("light", ColorMode::TrueColor);
  assert_eq!(
    light.effort_ramp(3).collect::<Vec<Style>>(),
    [(146, 120, 86), (134, 105, 58), (122, 90, 30)]
      .map(|(r, g, b)| Style::default().fg(Color(Paint::Rgb(r, g, b))))
  );
  let forge = Theme::builtin("forge", ColorMode::TrueColor);
  assert_eq!(
    forge.effort_ramp(1).collect::<Vec<Style>>(),
    [Style::default().fg(Color(Paint::Rgb(0xd4, 0xaf, 0x5d)))]
  );
}

/// The wash lifts the theme's background toward its lift end: the
/// `liftLight` end on a dark background, the `liftDark` end on a
/// light one. The builtin themes lift their own background (forge:
/// #1e1711), never a canvas written in code.
#[test]
fn the_wash_lifts_the_canvas_toward_the_lift_end() {
  let wash =
    |colors: serde_json::Value, mode: ColorMode| theme_with_colors(&colors, mode).highlight_wash();
  let tinted =
    serde_json::json!({ "background": "#050506", "liftLight": "#ff0000", "liftDark": "#00ff00" });
  let light =
    serde_json::json!({ "background": "#f0f0f0", "liftLight": "#ffffff", "liftDark": "#000000" });
  assert_eq!(
    [
      wash(tinted.clone(), ColorMode::TrueColor),
      wash(tinted, ColorMode::Color256),
      wash(light, ColorMode::TrueColor),
      Theme::builtin("forge", ColorMode::TrueColor).highlight_wash(),
    ],
    [
      Color(Paint::Rgb(25, 5, 6)),
      Color(Paint::Indexed(eukhe_bend::rules::color::to256([25, 5, 6]))),
      Color(Paint::Rgb(221, 221, 221)),
      Color(Paint::Rgb(46, 38, 31)),
    ]
  );
}

/// The contrast ladder steps toward the theme's lift ends: a red
/// `liftLight` gives a red-tinted band where a white one gives gray.
#[test]
fn the_selection_ladder_steps_toward_the_lift_end() {
  let band = |lift: &str| {
    theme_with_colors(
      &serde_json::json!({
          "selectedBg": "#222226",
          "userMessageBg": "#1a1a1f",
          "liftLight": lift,
          "liftDark": "#000000",
      }),
      ColorMode::TrueColor,
    )
    .soft_selection_style()
    .bg
  };
  assert_eq!(
    [band("#ff0000"), band("#ffffff")],
    [
      Some(Color(Paint::Rgb(140, 18, 20))),
      Some(Color(Paint::Rgb(54, 54, 58)))
    ]
  );
}

/// The ONE selection style paints the soft wash in every theme,
/// never the accent, never a bold modifier. A theme whose slots
/// resolve to no band (a `selectedBg` that is missing or
/// explicitly empty resolves to the terminal default, which paints
/// nothing) falls through to the onboarding wash (Macroscope
/// 2026-09-28: an unresolvable slot must fall through, not strand
/// the selection without a band).
#[test]
fn the_selection_style_is_the_soft_wash_never_the_accent() {
  let theme = Theme::builtin("forge", ColorMode::TrueColor);
  assert_eq!(
    theme.selection_row_style(),
    theme.soft_selection_style(),
    "eukhe: the selection paints the soft wash"
  );
  assert_ne!(
    theme.selection_row_style().bg,
    theme.fg_style(ThemeColor::Accent).fg,
    "the accent never rides the selection band"
  );
  let loud = theme_with_colors(
    &serde_json::json!({ "text": "#f4f4f5", "accent": "#ff00ff", "selectedBg": "#222226" }),
    ColorMode::TrueColor,
  );
  assert_eq!(
    loud.selection_row_style().bg,
    loud.soft_selection_style().bg,
    "the accent stays out of the band even when it is loud"
  );
  // An empty `selectedBg` resolves to Reset, which the band filters:
  // the wash takes the band.
  let empty_slot = theme_with_colors(
    &serde_json::json!({ "text": "#f4f4f5", "selectedBg": "" }),
    ColorMode::TrueColor,
  );
  assert_eq!(empty_slot.bg_color(ThemeBg::SelectedBg), Some(Color::RESET));
  assert_eq!(
    empty_slot.selection_row_style().bg,
    Some(empty_slot.highlight_wash()),
    "an empty selectedBg never paints Reset"
  );
}

/// The selection wash must READ (the operator's 2026-09-26 directive:
/// the panel redesign's selection was barely visible): every built-in
/// theme's wash clears [`SELECTION_MIN_LUMINANCE_DELTA`] over the
/// editor surface, in both color modes -- a 256-color terminal
/// evaluates the palette slots it actually paints.
#[test]
fn soft_selection_reads_off_the_editor_surface() {
  for name in ["forge", "dark", "light"] {
    for mode in [ColorMode::TrueColor, ColorMode::Color256] {
      let theme = Theme::builtin(name, mode);
      let wash = theme
        .soft_selection_style()
        .bg
        .expect("the selection wash paints a background");
      let surface = theme
        .bg_color(ThemeBg::UserMessageBg)
        .expect("the editor surface resolves");
      let (Some(wash_lum), Some(surface_lum)) =
        (quantized_luminance(wash), quantized_luminance(surface))
      else {
        panic!("{name}/{mode:?}: wash and surface must both evaluate");
      };
      assert!(
                    (wash_lum - surface_lum).abs() >= SELECTION_MIN_LUMINANCE_DELTA - 1.0,
                    "{name}/{mode:?}: wash {wash:?} lum {wash_lum:.2} vs surface {surface:?} lum {surface_lum:.2}"
                );
    }
  }
}

/// The ladder's pinned values: the wash clears the bar by stepping
/// from the selection toward the endpoint on its side of the surface
/// (the white `liftLight` for the dark themes, the black `liftDark`
/// for the light one), and the
/// 256-color palette keeps a slot the surface's slot separates from.
#[test]
fn soft_selection_pins_the_contrast_ladder_values() {
  let forge = Theme::builtin("forge", ColorMode::TrueColor);
  assert_eq!(
    forge.soft_selection_style().bg,
    Some(Color(Paint::Rgb(58, 51, 45)))
  );
  let forge256 = Theme::builtin("forge", ColorMode::Color256);
  assert_eq!(
    forge256.soft_selection_style().bg,
    Some(Color(Paint::Indexed(234)))
  );
  let dark = Theme::builtin("dark", ColorMode::TrueColor);
  assert_eq!(
    dark.soft_selection_style().bg,
    Some(Color(Paint::Rgb(80, 80, 95)))
  );
  let dark256 = Theme::builtin("dark", ColorMode::Color256);
  assert_eq!(
    dark256.soft_selection_style().bg,
    Some(Color(Paint::Indexed(244)))
  );
  let light = Theme::builtin("light", ColorMode::TrueColor);
  assert_eq!(
    light.soft_selection_style().bg,
    Some(Color(Paint::Rgb(202, 202, 218)))
  );
  let light256 = Theme::builtin("light", ColorMode::Color256);
  assert_eq!(
    light256.soft_selection_style().bg,
    Some(Color(Paint::Indexed(251)))
  );
}

/// No reliable blend base, no ladder: a base-ANSI selection (the
/// terminal defines its rendered color) keeps the plain selection --
/// TS's ANSI guard.
#[test]
fn soft_selection_keeps_the_plain_selection_without_a_blend_base() {
  let theme = theme_with_colors(
    &serde_json::json!({ "selectedBg": 4, "userMessageBg": "#1a1a1f" }),
    ColorMode::TrueColor,
  );
  assert_eq!(
    theme.soft_selection_style().bg,
    theme.bg_style(ThemeBg::SelectedBg).bg
  );
}

/// The selection band in every theme and color mode is the soft
/// wash, carries NO modifiers (a selected row's own styles stay its
/// own), and reads off its surface.
#[test]
fn the_selection_band_is_the_wash_and_reads_off_its_surface() {
  for name in ["forge", "dark", "light"] {
    for mode in [ColorMode::TrueColor, ColorMode::Color256] {
      let theme = Theme::builtin(name, mode);
      let selection = theme.selection_row_style();
      assert_eq!(
        selection.bg,
        theme.soft_selection_style().bg,
        "{name}/{mode:?}: the selection is the one light wash"
      );
      assert!(
        selection.add_modifier.is_empty(),
        "{name}/{mode:?}: the selection carries no modifiers"
      );
      let band = selection.bg.expect("the selection paints a background");
      let band_lum = quantized_luminance(band)
        .unwrap_or_else(|| panic!("{name}/{mode:?}: the band must evaluate"));
      let surface = theme
        .bg_color(ThemeBg::UserMessageBg)
        .and_then(quantized_luminance)
        .expect("the editor surface evaluates");
      assert!(
        (band_lum - surface).abs() >= SELECTION_MIN_LUMINANCE_DELTA - 1.0,
        "{name}/{mode:?}: the light band reads off its surface"
      );
    }
  }
}
