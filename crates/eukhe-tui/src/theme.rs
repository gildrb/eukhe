use crate::style::{Modifier, Style};
use eukhe_bend::rules::tui_color;
use eukhe_theme::{ColorValue, Mode, Palette, Rgb, Token};
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color(Paint);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Paint {
  Reset,
  Indexed(u8),
  Rgb(u8, u8, u8),
}

impl Color {
  const RESET: Color = Color(Paint::Reset);

  const fn rgb(rgb: Rgb) -> Color {
    Color(Paint::Rgb(rgb.r, rgb.g, rgb.b))
  }

  pub(crate) fn fg_sgr(self) -> String {
    self.sgr("39", "38")
  }

  pub(crate) fn bg_sgr(self) -> String {
    self.sgr("49", "48")
  }

  fn sgr(self, reset: &str, set: &str) -> String {
    match self.0 {
      Paint::Reset => reset.to_owned(),
      Paint::Indexed(index) => format!("{set};5;{index}"),
      Paint::Rgb(r, g, b) => format!("{set};2;{r};{g};{b}"),
    }
  }

  fn known_rgb(self) -> Option<Rgb> {
    match self.0 {
      Paint::Rgb(r, g, b) => Some(Rgb::new(r, g, b)),
      Paint::Indexed(index) => (!eukhe_theme::is_terminal_defined(index))
        .then(|| Rgb::from_channels(eukhe_bend::rules::color::ansi256(index))),
      Paint::Reset => None,
    }
  }
}

impl fmt::Debug for Color {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    self.0.fmt(f)
  }
}

macro_rules! slots {
    ($(#[$doc:meta])* $vis:vis enum $name:ident { $($slot:ident),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        $vis enum $name { $($slot),+ }

        impl $name {
            const COUNT: usize = [$(Self::$slot),+].len();
        }
    };
}

slots! {
    pub enum ThemeColor {
        Accent,
        Border,
        BorderAccent,
        BorderMuted,
        Success,
        Error,
        Warning,
        Muted,
        Dim,
        Text,
        ThinkingText,
        UserMessageText,
        CustomMessageText,
        CustomMessageLabel,
        RefinementHeader,
        RefinementSummary,
        ToolTitle,
        ToolOutput,
        MdBody,
        MdHeading,
        MdLink,
        MdLinkUrl,
        MdCode,
        MdCodeBlock,
        MdCodeBlockBorder,
        MdQuote,
        MdQuoteBorder,
        MdHr,
        MdListBullet,
        ToolDiffAdded,
        ToolDiffRemoved,
        ToolDiffText,
        ToolDiffContext,
        SyntaxComment,
        SyntaxKeyword,
        SyntaxFunction,
        SyntaxVariable,
        SyntaxString,
        SyntaxNumber,
        SyntaxType,
        SyntaxOperator,
        SyntaxPunctuation,
        ContextHigh,
        BashMode,
    }
}

slots! {
    pub enum ThemeBg {
        SelectedBg,
        UserMessageBg,
        CustomMessageBg,
        ToolPendingBg,
        ToolSuccessBg,
        ToolErrorBg,
        ToolDiffAddedBg,
        ToolDiffRemovedBg,
        ToolPanelBg,
    }
}

slots! {
    enum ThemeRgb {
        EffortLow,
        EffortHigh,
        LiftLight,
        LiftDark,
        Canvas,
    }
}

struct Roles {
  fg: [Token; ThemeColor::COUNT],
  bg: [Token; ThemeBg::COUNT],
  rgb: [Token; ThemeRgb::COUNT],
}

static ROLES: LazyLock<Roles> = LazyLock::new(Roles::from_core);

impl Roles {
  /// # Panics
  fn from_core() -> Roles {
    let tokens: Vec<Token> = tui_color::roles()
      .into_iter()
      .map(|index| Token::ALL[index])
      .collect();
    let (fg, rest) = tokens.split_at(ThemeColor::COUNT);
    let (bg, rgb) = rest.split_at(ThemeBg::COUNT);
    let slots = "the core names one token per color slot";
    Roles {
      fg: fg.try_into().expect(slots),
      bg: bg.try_into().expect(slots),
      rgb: rgb.try_into().expect(slots),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
  TrueColor,
  Color256,
}

#[must_use]
pub fn detect_color_mode() -> ColorMode {
  let colorterm = std::env::var("COLORTERM").unwrap_or_default();
  if colorterm == "truecolor" || colorterm == "24bit" {
    return ColorMode::TrueColor;
  }
  if std::env::var_os("WT_SESSION").is_some() {
    return ColorMode::TrueColor;
  }
  let term = std::env::var("TERM").unwrap_or_default();
  if term == "dumb" || term.is_empty() || term == "linux" {
    return ColorMode::Color256;
  }
  if std::env::var("TERM_PROGRAM").as_deref() == Ok("Apple_Terminal") {
    return ColorMode::Color256;
  }
  let in_tmux = std::env::var_os("TMUX").is_some() || term.starts_with("tmux");
  let genuine_screen =
    term == "screen" || term.starts_with("screen-") || term.starts_with("screen.");
  if !in_tmux && genuine_screen {
    return ColorMode::Color256;
  }
  ColorMode::TrueColor
}

fn to_terminal_color(color: Color, mode: ColorMode) -> Color {
  match (color.0, mode) {
    (Paint::Rgb(r, g, b), ColorMode::Color256) => {
      Color(Paint::Indexed(eukhe_bend::rules::color::to256([r, g, b])))
    }
    (Paint::Rgb(..) | Paint::Indexed(_) | Paint::Reset, ColorMode::TrueColor)
    | (Paint::Indexed(_) | Paint::Reset, ColorMode::Color256) => color,
  }
}

fn channels(rgb: Rgb) -> tui_color::Rgb {
  [rgb.r, rgb.g, rgb.b]
}

#[derive(Debug, Default, Clone)]
struct EffortRamps(Arc<Mutex<HashMap<usize, Arc<[Rgb]>>>>);

pub(crate) const SELECTION_MIN_LUMINANCE_DELTA: f64 = 28.0;

const SELECTION_MAX_BLEND_ALPHA: f32 = 0.5;

const SELECTION_BLEND_STEP: f32 = 0.05;

fn luminance(rgb: Rgb) -> f64 {
  0.299 * f64::from(rgb.r) + 0.587 * f64::from(rgb.g) + 0.114 * f64::from(rgb.b)
}

pub(crate) fn quantized_luminance(color: Color) -> Option<f64> {
  color.known_rgb().map(luminance)
}

fn blend(top: Rgb, bottom: Rgb, alpha: f64) -> Rgb {
  let channel = |top: u8, bottom: u8| {
    (f64::from(top) * alpha + f64::from(bottom) * (1.0 - alpha))
      .round()
      .clamp(0.0, 255.0) as u8
  };
  Rgb::new(
    channel(top.r, bottom.r),
    channel(top.g, bottom.g),
    channel(top.b, bottom.b),
  )
}

const HIGHLIGHT_LIFT: f64 = 0.08;

static NEXT_THEME_GENERATION: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
pub struct Theme {
  pub name: String,
  fg: [Style; ThemeColor::COUNT],
  bg: [Option<Color>; ThemeBg::COUNT],
  rgb: [Rgb; ThemeRgb::COUNT],
  canvas_mode: Mode,
  pub mode: ColorMode,
  generation: u64,
  effort_ramps: EffortRamps,
}

impl PartialEq for Theme {
  fn eq(&self, other: &Self) -> bool {
    self.generation == other.generation
      || (self.name == other.name
        && self.fg == other.fg
        && self.bg == other.bg
        && self.rgb == other.rgb
        && self.canvas_mode == other.canvas_mode
        && self.mode == other.mode)
  }
}

impl Theme {
  #[must_use]
  pub fn from_palette(palette: &Palette, mode: ColorMode) -> Theme {
    let color = |token: Token| {
      let color = match palette.value(token) {
        ColorValue::Default => Color::RESET,
        ColorValue::Indexed(index) => Color(Paint::Indexed(index)),
        ColorValue::Rgb(rgb) => Color::rgb(rgb),
      };
      to_terminal_color(color, mode)
    };
    Theme {
      name: palette.name().to_string(),
      fg: ROLES.fg.map(|token| Style::default().fg(color(token))),
      bg: ROLES.bg.map(|token| Some(color(token))),
      rgb: ROLES.rgb.map(|token| palette.rgb(token)),
      canvas_mode: palette.mode(),
      mode,
      generation: NEXT_THEME_GENERATION.fetch_add(1, Ordering::Relaxed),
      effort_ramps: EffortRamps::default(),
    }
  }

  /// # Panics
  #[must_use]
  pub fn builtin(name: &str, mode: ColorMode) -> Theme {
    let palette = Palette::builtin(name, crate::theme_rules::THEME_RULES)
      .unwrap_or_else(|| panic!("{name} is not a builtin theme"));
    Theme::from_palette(&palette, mode)
  }

  #[must_use]
  pub fn fg_style(&self, color: ThemeColor) -> Style {
    self.fg[color as usize]
  }

  #[must_use]
  pub fn bg_style(&self, color: ThemeBg) -> Style {
    self
      .bg_color(color)
      .map_or_else(Style::default, |bg| Style::default().bg(bg))
  }

  #[must_use]
  pub fn bg_color(&self, color: ThemeBg) -> Option<Color> {
    self.bg[color as usize]
  }

  pub(crate) fn generation(&self) -> u64 {
    self.generation
  }

  pub fn fg(&self, color: ThemeColor, text: impl Into<String>) -> crate::Span {
    crate::Span::styled(text.into(), self.fg_style(color))
  }

  pub fn fg_span(&self, color: ThemeColor, text: impl Into<String>) -> crate::Span {
    self.fg(color, text)
  }

  #[must_use]
  pub fn bold(&self, span: crate::Span) -> crate::Span {
    span_with(span, Modifier::BOLD)
  }

  #[must_use]
  pub fn italic(&self, span: crate::Span) -> crate::Span {
    span_with(span, Modifier::ITALIC)
  }

  #[must_use]
  pub fn underline(&self, span: crate::Span) -> crate::Span {
    span_with(span, Modifier::UNDERLINED)
  }

  #[must_use]
  pub fn strikethrough(&self, span: crate::Span) -> crate::Span {
    span_with(span, Modifier::CROSSED_OUT)
  }

  #[must_use]
  pub fn bg_paint(&self, color: ThemeBg, line: crate::Line) -> crate::Line {
    let style = self.bg_style(color);
    line
      .into_iter()
      .map(|mut span| {
        span.style = span.style.patch(style);
        span
      })
      .collect()
  }

  /// # Panics
  pub fn effort_ramp(&self, rungs: usize) -> impl Iterator<Item = Style> + '_ {
    let ramp = Arc::clone(
      self
        .effort_ramps
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(rungs)
        .or_insert_with(|| {
          tui_color::ramp(
            channels(self.rgb[ThemeRgb::EffortLow as usize]),
            channels(self.rgb[ThemeRgb::EffortHigh as usize]),
            rungs,
          )
          .into_iter()
          .map(|[r, g, b]| Rgb::new(r, g, b))
          .collect()
        }),
    );
    (0..ramp.len())
      .map(move |rung| Style::default().fg(to_terminal_color(Color::rgb(ramp[rung]), self.mode)))
  }

  pub(crate) fn highlight_wash(&self) -> Color {
    let lift = match self.canvas_mode {
      Mode::Dark => ThemeRgb::LiftLight,
      Mode::Light => ThemeRgb::LiftDark,
    };
    let washed = blend(
      self.rgb[lift as usize],
      self.rgb[ThemeRgb::Canvas as usize],
      HIGHLIGHT_LIFT,
    );
    to_terminal_color(Color::rgb(washed), self.mode)
  }

  #[must_use]
  pub fn soft_selection_style(&self) -> Style {
    let (Some(selection), Some(editor_surface)) = (
      self
        .bg_color(ThemeBg::SelectedBg)
        .and_then(Color::known_rgb),
      self
        .bg_color(ThemeBg::UserMessageBg)
        .and_then(Color::known_rgb),
    ) else {
      return self.bg_style(ThemeBg::SelectedBg);
    };
    let surface_ansi = to_terminal_color(Color::rgb(editor_surface), self.mode);
    let selection_render_luminance =
      quantized_luminance(to_terminal_color(Color::rgb(selection), self.mode))
        .unwrap_or_else(|| luminance(selection));
    let surface_render_luminance =
      quantized_luminance(surface_ansi).unwrap_or_else(|| luminance(editor_surface));
    let reads = |candidate: Color| {
      quantized_luminance(candidate).is_none_or(|candidate_luminance| {
        (candidate_luminance - surface_render_luminance).abs() >= SELECTION_MIN_LUMINANCE_DELTA
      })
    };
    for alpha in [0.5, 0.75, 1.0] {
      let adjusted = to_terminal_color(
        Color::rgb(blend(selection, editor_surface, alpha)),
        self.mode,
      );
      if adjusted != surface_ansi && reads(adjusted) {
        return Style::default().bg(adjusted);
      }
    }
    let delta = (selection_render_luminance - surface_render_luminance).abs();
    let (light, dark) = (
      self.rgb[ThemeRgb::LiftLight as usize],
      self.rgb[ThemeRgb::LiftDark as usize],
    );
    let endpoints = if selection_render_luminance >= surface_render_luminance {
      [light, dark]
    } else {
      [dark, light]
    };
    let mut best: Option<Color> = None;
    let mut best_delta = delta;
    for endpoint in endpoints {
      let spread = luminance(endpoint) - selection_render_luminance;
      if spread == 0.0 {
        continue;
      }
      let target = surface_render_luminance + spread.signum() * SELECTION_MIN_LUMINANCE_DELTA;
      let base_alpha = ((target - selection_render_luminance) / spread)
        .clamp(0.0, f64::from(SELECTION_MAX_BLEND_ALPHA));
      let mut alphas = Vec::new();
      let mut alpha = base_alpha as f32;
      while alpha < SELECTION_MAX_BLEND_ALPHA {
        alphas.push(alpha);
        alpha += SELECTION_BLEND_STEP;
      }
      alphas.push(SELECTION_MAX_BLEND_ALPHA);
      for alpha in alphas {
        let candidate = to_terminal_color(
          Color::rgb(blend(endpoint, selection, f64::from(alpha))),
          self.mode,
        );
        let Some(candidate_luminance) = quantized_luminance(candidate) else {
          continue;
        };
        let result_delta = (candidate_luminance - surface_render_luminance).abs();
        if result_delta >= SELECTION_MIN_LUMINANCE_DELTA - 1.0 {
          best = Some(candidate);
          best_delta = result_delta;
          break;
        }
        if result_delta > best_delta {
          best = Some(candidate);
          best_delta = result_delta;
        }
      }
      if best.is_some() && best_delta >= SELECTION_MIN_LUMINANCE_DELTA - 1.0 {
        break;
      }
    }
    match best {
      Some(candidate) => Style::default().bg(candidate),
      None => self.bg_style(ThemeBg::SelectedBg),
    }
  }

  #[must_use]
  pub fn selection_row_style(&self) -> Style {
    let band = self
      .soft_selection_style()
      .bg
      .filter(|color| *color != Color::RESET)
      .unwrap_or_else(|| self.highlight_wash());
    Style::default().bg(band)
  }

  #[must_use]
  pub fn selection_paint(&self, line: crate::Line) -> crate::Line {
    let style = self.selection_row_style();
    line
      .into_iter()
      .map(|mut span| {
        span.style = span.style.patch(style);
        span
      })
      .collect()
  }
}

fn span_with(span: crate::Span, modifier: Modifier) -> crate::Span {
  let mut s = span;
  s.style = s.style.add_modifier(modifier);
  s
}

/// # Panics
#[cfg(test)]
pub(crate) fn theme_with_colors(overrides: &serde_json::Value, mode: ColorMode) -> Theme {
  let mut colors: serde_json::Map<String, serde_json::Value> = Token::ALL
    .into_iter()
    .filter(|token| {
      !matches!(
        token,
        Token::RefinementHeader
          | Token::RefinementSummary
          | Token::MdBody
          | Token::Background
          | Token::Foreground
      )
    })
    .map(|token| (token.name().to_string(), serde_json::Value::from("")))
    .collect();
  colors.extend(overrides.as_object().expect("an object").clone());
  let file = serde_json::json!({ "name": "custom", "colors": colors });
  let palette =
    Palette::parse(&file.to_string(), crate::theme_rules::THEME_RULES).expect("a valid theme");
  Theme::from_palette(&palette, mode)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn palette_slots_render_in_the_terminal_color_mode() {
    let palette = Palette::builtin("forge", crate::theme_rules::THEME_RULES).expect("forge");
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

  #[test]
  fn the_wash_lifts_the_canvas_toward_the_lift_end() {
    let wash = |colors: serde_json::Value, mode: ColorMode| {
      theme_with_colors(&colors, mode).highlight_wash()
    };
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
}
