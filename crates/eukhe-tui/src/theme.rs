use crate::style::{Modifier, Style};
use eukhe_bend::rules::tui_color;
use eukhe_theme::{ColorValue, Mode, Palette, Rgb, Token};
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

/// A terminal color. Only the theme module makes one (the value is
/// private): other code gets colors from a [`Theme`] and cannot write
/// one. The SGR encoding reads it through [`Color::fg_sgr`] and
/// [`Color::bg_sgr`].
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color(Paint);

/// What a [`Color`] paints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Paint {
  /// The terminal's default color (SGR 39 / 49).
  Reset,
  /// A 256-color palette index (SGR 38;5 / 48;5).
  Indexed(u8),
  /// A 24-bit color (SGR 38;2 / 48;2).
  Rgb(u8, u8, u8),
}

impl Color {
  const RESET: Color = Color(Paint::Reset);

  const fn rgb(rgb: Rgb) -> Color {
    Color(Paint::Rgb(rgb.r, rgb.g, rgb.b))
  }

  /// The SGR parameters that paint this color as the foreground.
  pub(crate) fn fg_sgr(self) -> String {
    self.sgr("39", "38")
  }

  /// The SGR parameters that paint this color as the background.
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

  /// The RGB this color paints where the terminal does not decide it:
  /// none for the terminal default and the base ANSI slots (0-15).
  fn known_rgb(self) -> Option<Rgb> {
    match self.0 {
      Paint::Rgb(r, g, b) => Some(Rgb::new(r, g, b)),
      Paint::Indexed(index) => (!eukhe_theme::is_terminal_defined(index))
        .then(|| Rgb::from_channels(eukhe_bend::rules::color::ansi256(index))),
      Paint::Reset => None,
    }
  }
}

/// The variant form, `Rgb(1, 2, 3)`, which the [`Style`] builder chain
/// prints after `Color::`.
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
    /// The theme colors the terminal UI computes with instead of painting
    /// them as they are: the effort ramp's two ends, the two ends a selection
    /// band lifts toward, and the canvas (the theme's background) that the
    /// onboarding wash lifts from.
    enum ThemeRgb {
        EffortLow,
        EffortHigh,
        LiftLight,
        LiftDark,
        Canvas,
    }
}

/// The theme token of every color slot, decided by the compiled core
/// (`bend/tui_color.bend` `roles`, entry `bend/ffi_tui_color.bend`): the
/// ink slots ([`ThemeColor`]), the surface slots ([`ThemeBg`]) and the
/// colors the UI computes with ([`ThemeRgb`]), each in declaration order.
struct Roles {
  fg: [Token; ThemeColor::COUNT],
  bg: [Token; ThemeBg::COUNT],
  rgb: [Token; ThemeRgb::COUNT],
}

/// The roles, asked of the core once per process (they are constant).
static ROLES: LazyLock<Roles> = LazyLock::new(Roles::from_core);

impl Roles {
  /// # Panics
  ///
  /// When the core names another count of slots or a token past the
  /// table: an inconsistent build (`laws/tui_color.bend`
  /// `tui_roles_cover` holds 58 distinct tokens below 58).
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

/// TS `detectColorMode`: truecolor unless the terminal is truly limited.
/// tmux reports `screen*` but forwards 24-bit color, so it stays truecolor;
/// only genuine GNU screen (no `$TMUX`) falls back to the 256-color cube.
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

/// The channels of a color, as the core reads them.
fn channels(rgb: Rgb) -> tui_color::Rgb {
  [rgb.r, rgb.g, rgb.b]
}

/// The effort ramps a theme has drawn, by rung count: the core computes
/// each once per theme (clones share them), not once per frame.
#[derive(Debug, Default, Clone)]
struct EffortRamps(Arc<Mutex<HashMap<usize, Arc<[Rgb]>>>>);

/// How far a selection wash must stand off the surface it renders on:
/// TS `SELECTION_MIN_LUMINANCE_DELTA` -- "Selection rows must stand out
/// clearly, much more than passive surfaces" (TS theme.ts). The operator's
/// 2026-09-26 directive makes the bar binding for the panel redesign's
/// selection: a wash within a few luminance points of the surface reads as
/// no selection at all.
pub(crate) const SELECTION_MIN_LUMINANCE_DELTA: f64 = 28.0;

/// The contrast lift's blend cap (TS `SELECTION_MAX_BLEND_ALPHA`): the
/// wash never lifts further than halfway toward the endpoint.
const SELECTION_MAX_BLEND_ALPHA: f32 = 0.5;

/// The contrast lift's step (TS `SELECTION_BLEND_STEP`).
const SELECTION_BLEND_STEP: f32 = 0.05;

/// The perceived-lightness blend TS weighs every color decision with
/// (TS `luminance`).
fn luminance(rgb: Rgb) -> f64 {
  0.299 * f64::from(rgb.r) + 0.587 * f64::from(rgb.g) + 0.114 * f64::from(rgb.b)
}

/// The luminance of what actually renders: a 256-color terminal paints the
/// palette slot, not the configured RGB (the quantized candidate evaluates
/// through this; base ANSI slots stay unknown).
pub(crate) fn quantized_luminance(color: Color) -> Option<f64> {
  color.known_rgb().map(luminance)
}

/// `alpha` of `top` over `1 - alpha` of `bottom`, per channel.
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

/// How far the onboarding wash lifts the canvas toward the lift end (TS
/// `HIGHLIGHT_LIFT`).
const HIGHLIGHT_LIFT: f64 = 0.08;

/// Source of [`Theme::generation`]: every resolved theme gets a fresh one.
static NEXT_THEME_GENERATION: AtomicU64 = AtomicU64::new(0);

/// The active theme: resolved styles per color slot, indexed by the slot
/// enum's discriminant.
#[derive(Debug, Clone)]
pub struct Theme {
  pub name: String,
  fg: [Style; ThemeColor::COUNT],
  bg: [Option<Color>; ThemeBg::COUNT],
  /// The colors the theme computes with ([`ThemeRgb`]), as the palette
  /// paints them (`Palette::rgb`): blends mix the true colors and
  /// quantize their result per [`Theme::mode`].
  rgb: [Rgb; ThemeRgb::COUNT],
  /// Light or dark, by the background's luminance (never the name).
  canvas_mode: Mode,
  pub mode: ColorMode,
  /// Identity of this resolution: clones share it, so equal generations
  /// mean equal themes without comparing the tables.
  generation: u64,
  /// The effort ramps drawn so far ([`Theme::effort_ramp`]).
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
  /// Render a resolved palette for a terminal of `mode`: the terminal
  /// default (`""`) is the terminal's own color, an index stays an
  /// index, and a `#rrggbb` value quantizes in a 256-color terminal.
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

  /// A bundled theme ([`eukhe_theme::BUILTIN_THEME_NAMES`]).
  /// User-facing names resolve through [`eukhe_theme::ThemeSources`],
  /// which reports unknown names.
  ///
  /// # Panics
  ///
  /// Panics when `name` is not a builtin: callers name builtins
  /// statically.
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

  /// Identity of this resolution (shared by clones): a frame compares
  /// it to skip re-checking an unchanged theme.
  pub(crate) fn generation(&self) -> u64 {
    self.generation
  }

  /// `theme.fg("muted", text)` equivalent.
  pub fn fg(&self, color: ThemeColor, text: impl Into<String>) -> crate::Span {
    crate::Span::styled(text.into(), self.fg_style(color))
  }

  pub fn fg_span(&self, color: ThemeColor, text: impl Into<String>) -> crate::Span {
    self.fg(color, text)
  }

  /// Bold helper (chalk.bold equivalent).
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

  /// Background-paint helper: apply a bg style to whole line content.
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

  /// The effort ramp for a ladder of `rungs` levels: the style of each
  /// rung, lowest first, from the theme's `effortLow` toward its
  /// `effortHigh`, as the compiled core draws it (`bend/tui_color.bend`
  /// `ramp`; the last rung is `effortHigh`). The core draws each length
  /// once per theme.
  ///
  /// # Panics
  ///
  /// When `rungs` is above [`tui_color::RAMP_MAX`]: callers pass a
  /// model's effort ladder, a few levels of the level vocabulary.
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

  /// The selected-row wash (TS `onboardingHighlightBackground`): the
  /// canvas (the theme's background, `Palette::rgb`) lifted a few
  /// percent toward `liftLight` on a dark theme and `liftDark` on a
  /// light one (the mode comes from the background, never the name),
  /// quantized per [`Theme::mode`].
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

  /// Row-selection highlight for menu rows (TS
  /// `getSoftSelectionBackgroundColor`): the selection color blended
  /// halfway toward the editor surface -- a softer band than the full
  /// selection block. Non-RGB palettes have no reliable blend base, so
  /// they keep the plain selection background.
  ///
  /// The halfway blend is kept only when it still READS against the
  /// surface: every built-in theme's selection sits a few luminance
  /// points off the editor surface, so the blend used to paint as a
  /// near-invisible wash -- the operator could not tell which row was
  /// selected (the operator's 2026-09-26 directive: the panel redesign's
  /// selection must be unmistakable). When the blend cannot clear
  /// [`SELECTION_MIN_LUMINANCE_DELTA`] over the surface, the wash steps
  /// toward the theme's lift end -- `liftLight` when the selection
  /// reads lighter than the surface, `liftDark` when it reads darker --
  /// until it
  /// clears the bar (TS `getSelectionBackgroundColor`'s endpoint ladder,
  /// anchored to the editor surface because the TUI cannot query the
  /// terminal's own background the way TS's `getDefaultTerminalColors`
  /// does; the endpoint machinery is TS's own, TS `theme.ts`:207-209
  /// "Selection rows must stand out clearly, much more than passive
  /// surfaces"). Candidates evaluate after [`Theme::mode`]
  /// quantization, so a 256-color terminal keeps a wash the palette
  /// actually separates from the surface.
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
    // Half contrast by default; strengthen the blend only when the
    // quantized wash still separates from the editor surface AND reads.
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
    if let Some(candidate) = best {
      Style::default().bg(candidate)
    } else {
      self.bg_style(ThemeBg::SelectedBg)
    }
  }

  /// The ONE selected-row style every activity surface paints (the
  /// operator's consistency rule: the selected row's background is
  /// IDENTICAL across the dock's groups, the agents view's rows, the
  /// heartbeats picker, and the bash view -- one style, not
  /// per-surface copies): the soft wash the menu panels' selected rows
  /// carry ([`Theme::soft_selection_style`]). Each surface keeps its
  /// own foreground colors; the style patches only the background,
  /// with no extra modifiers. A theme whose slots resolve to no band
  /// (a `selectedBg` that is missing or explicitly empty resolves to
  /// the terminal default, which paints nothing) falls through to the
  /// onboarding wash, so a selected row always reads as selected
  /// (Macroscope PR #2908's contract).
  #[must_use]
  pub fn selection_row_style(&self) -> Style {
    let band = self
      .soft_selection_style()
      .bg
      .filter(|color| *color != Color::RESET)
      .unwrap_or_else(|| self.highlight_wash());
    Style::default().bg(band)
  }

  /// Paint one line's spans with [`Theme::selection_row_style`] --
  /// the `bg_paint` counterpart for the one selection style: each
  /// span keeps its own foreground, gains the one band.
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

/// Tests: a theme whose required tokens are all the terminal default
/// (`""`), with the `colors` entries of `overrides` (a JSON object) on
/// top, rendered for `mode`.
///
/// # Panics
///
/// Panics when the result is not a valid theme.
#[cfg(test)]
pub(crate) fn theme_with_colors(overrides: &serde_json::Value, mode: ColorMode) -> Theme {
  let mut colors: serde_json::Map<String, serde_json::Value> = Token::ALL
    .into_iter()
    .filter(|token| {
      // The optional tokens: a file may leave them to their fallbacks.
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
#[path = "theme_tests.rs"]
mod tests;
