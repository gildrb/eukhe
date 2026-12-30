use eukhe_types::ai::{Model, ModelThinkingLevel};
use eukhe_types::JsNumber;
use std::fmt::Write;

use super::{detail_is_wide, EffortLayout, ModelPicker};

/// A compact provider glyph shown before each model label.
pub(crate) fn provider_icon(provider: &str) -> &'static str {
  match provider {
    "anthropic" => "✳",
    "openai" => "◎",
    "google" | "google-vertex" => "◉",
    "openrouter" => "⇄",
    "local" | "local-inference" => "⌂",
    "mistral" => "▰",
    "xai" => "𝕏",
    _ => "◆",
  }
}
use crate::input::keybindings::KeybindingsManager;
use crate::panels::menu_panel::{
  hint_row, menu_row, no_match_row, scroll_row, search_field_lines, MenuSegment,
};
use crate::panels::model_labels as labels;
use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::width::str_width;
use crate::{Line, Span};

/// The search field's placeholder (TS `MenuSearchInput("Search models")`).
const SEARCH_PLACEHOLDER: &str = "Search models";

/// The price detail block's unit label (TS `PRICE_UNIT_TEXT`).
const PRICE_UNIT_TEXT: &str = "$ / 1M tokens";

/// Wide detail columns must still fit the longest label, "Cached input".
const PRICE_COLUMN_MIN_WIDTH: usize = 13;

/// Render the picker's frame: the inline menu panel plus the model/effort
/// hint row (TS `ConfigurationMenuComponent.render` composition).
pub(super) fn render(
  picker: &mut ModelPicker,
  theme: &Theme,
  width: usize,
  kb: &KeybindingsManager,
) -> Vec<Line> {
  picker.render_width = width;
  picker.visible_items = picker.list_layout();

  let mut lines = Vec::new();
  if picker.has_scoped_models() {
    let muted = |text: &str| theme.fg_span(ThemeColor::Muted, text.to_string());
    let (all, scoped) = if picker.scoped_side() {
      (muted("all"), theme.fg_span(ThemeColor::Accent, "scoped"))
    } else {
      (theme.fg_span(ThemeColor::Accent, "all"), muted("scoped"))
    };
    let mut line = vec![
      muted(" Scope: "),
      all,
      muted(" | "),
      scoped,
      muted(crate::render::glyphs::SEP),
    ];
    if let Some(key) = kb.first_label("app.model.toggleScope") {
      line.push(theme.fg_span(ThemeColor::Dim, key));
      line.push(muted(" scope (all/scoped)"));
    }
    lines.push(crate::render::width::truncate_line(
      &line,
      width,
      crate::render::glyphs::ELLIPSIS,
    ));
  }
  lines.extend(search_field_lines(
    theme,
    width,
    picker.query(),
    picker.search_cursor(),
    true,
    SEARCH_PLACEHOLDER,
  ));

  let (start, end) = picker.filtered_window();
  let window: Vec<_> = picker.filtered[start..end]
    .iter()
    .map(|&index| picker.row_at(index))
    .collect();
  let effort_layout = picker.effort_layout(&window);
  let display: Vec<String> = window
    .iter()
    .map(|model| format!("{}{}", model.label, model.metrics))
    .collect();
  let labels: Vec<_> = display.iter().map(String::as_str).collect();
  let shared = labels::shared_prefixes(&labels);
  for (offset, ((model, shared), display)) in window.iter().zip(shared).zip(&display).enumerate() {
    let row = Row {
      label: display.as_str(),
      trailing: &model.trailing,
      shared,
      selected: start + offset == picker.selected,
    };
    let (primary, trailing) = row_primary(theme, &row, model.effort, effort_layout, width);
    lines.push(menu_row(theme, width, primary, trailing, row.selected));
  }

  let filtered_len = picker.filtered_len();
  // The scroll indicator shows the selection's position in the full list.
  if window.len() < filtered_len {
    lines.push(scroll_row(theme, width, picker.selected + 1, filtered_len));
  }

  if let Some(model) = picker.selected_model() {
    if picker.detail_rows() > 0 {
      lines.extend(detail_lines(
        theme,
        width,
        model,
        picker.runtime_perf(&ModelPicker::model_key_provider(&model.provider, &model.id)),
      ));
    }
  } else if picker.waiting_for_catalog {
    lines.push(no_match_row(theme, width, "Loading models..."));
  } else {
    lines.push(no_match_row(theme, width, "No matching models"));
  }

  lines.push(hint_line(theme, width, kb));
  lines.push(Vec::new());
  lines
}

/// One listed row's facts: its label, the graphemes the label shares with
/// the most similar other visible label ([`labels::shared_prefixes`]), and
/// whether the row is selected.
struct Row<'a> {
  label: &'a str,
  trailing: &'a [MenuSegment<'a>],
  shared: usize,
  selected: bool,
}

/// The primary cell of one row: the model's label, or the label with the
/// inline effort cluster (arrows, squares, level label) when the window
/// fits it. A label wider than its column is cut so the visible rows still
/// differ ([`labels::cut_label`]); the selected row shows its label whole
/// when the row has the room, taking the trailing segments' columns for
/// it.
fn row_primary<'a>(
  theme: &Theme,
  row: &Row<'a>,
  effort: Option<(&[ModelThinkingLevel], ModelThinkingLevel)>,
  layout: EffortLayout,
  width: usize,
) -> (Line, &'a [MenuSegment<'a>]) {
  // The row inside the marker column.
  let inner = width.saturating_sub(2).max(1);
  let Some((levels, effort)) = effort.filter(|_| layout.show_cluster) else {
    let (room, trailing) = if row.selected && str_width(row.label) > layout.name_room {
      (inner, &[][..])
    } else {
      (layout.name_room, row.trailing)
    };
    let name = labels::cut_label(row.label, row.shared, room);
    return (vec![Span::raw(name)], trailing);
  };
  let RowName {
    text: name,
    trailing,
    show_label,
  } = cluster_row_name(row, layout, inner);
  // A widened selected name pushes the cluster right by what it took.
  let gap = layout
    .gap
    .saturating_sub(str_width(&name).saturating_sub(layout.name_column))
    .max(1);
  let mut primary: Line = vec![Span::raw(name)];
  primary.push(Span::raw(" ".repeat(gap)));
  // Arrow slots: only the selected row shows the effort-adjustment arrows.
  let arrow = |glyph| {
    if row.selected {
      theme.fg_span(ThemeColor::Dim, glyph)
    } else {
      Span::raw(" ")
    }
  };
  primary.push(arrow(crate::render::glyphs::LEFT));
  primary.push(Span::raw(" "));
  primary.extend(effort_square_spans(
    theme,
    levels,
    effort,
    layout.square_slots,
    row.selected,
  ));
  primary.push(Span::raw(" "));
  primary.push(arrow(crate::render::glyphs::RIGHT));
  primary.push(Span::raw(" "));
  if show_label {
    let mut label = effort.wire_name().to_string();
    let pad = layout.label_width.saturating_sub(label.chars().count());
    label.push_str(&" ".repeat(pad));
    primary.push(theme.fg_span(ThemeColor::Muted, label));
  }
  (primary, trailing)
}

/// The name cell of a row with the effort cluster and what the rest of
/// the row keeps.
struct RowName<'a> {
  text: String,
  trailing: &'a [MenuSegment<'a>],
  /// The row shows the level label after the squares.
  show_label: bool,
}

/// A label that fits the name column fills it. The selected row widens
/// past the column into the trailing segments' columns, and gives up its
/// level label (the squares still show the level) when that lets the
/// whole label show. Any other label is cut to the column.
fn cluster_row_name<'a>(row: &Row<'a>, layout: EffortLayout, inner: usize) -> RowName<'a> {
  let cut = |room| labels::cut_label(row.label, row.shared, room).into_owned();
  let label_width = str_width(row.label);
  // The name's room beside the cluster, one space between them.
  let room = |with_level: bool| {
    let level = if with_level { layout.label_width } else { 0 };
    inner.saturating_sub(6 + layout.square_slots + level + 1)
  };
  let show_label = layout.show_label && (room(true) >= label_width || room(false) < label_width);
  if row.selected && room(show_label) > layout.name_column {
    return RowName {
      text: cut(room(show_label)),
      trailing: &[],
      show_label,
    };
  }
  let mut text = cut(layout.name_column);
  let pad = layout.name_column.saturating_sub(str_width(&text));
  text.extend(std::iter::repeat_n(' ', pad));
  RowName {
    text,
    trailing: row.trailing,
    show_label: layout.show_label,
  }
}

/// The effort squares (TS `renderEffortSquares`): one slot per on-level,
/// filled up to the current effort, padded to the row's slot count. On
/// the selected row each filled square paints its rung of the theme's
/// effort ramp over the model's ladder ([`Theme::effort_ramp`]).
fn effort_square_spans(
  theme: &Theme,
  levels: &[ModelThinkingLevel],
  effort: ModelThinkingLevel,
  square_slots: usize,
  selected: bool,
) -> Line {
  let mut on_levels = levels
    .iter()
    .filter(|&&level| level != ModelThinkingLevel::Off);
  let count = on_levels.clone().count();
  if count == 0 {
    return Vec::new();
  }
  let filled = on_levels
    .position(|level| *level == effort)
    .map_or(0, |position| position + 1);
  let mut spans = Vec::with_capacity(count + 1);
  for (index, rung) in theme.effort_ramp(count).enumerate() {
    if index < filled {
      // Filled squares: the effort ramp on the selected row, muted
      // elsewhere.
      if selected {
        spans.push(Span::styled(
          crate::render::glyphs::METER_ON.to_string(),
          rung,
        ));
      } else {
        spans.push(theme.fg_span(ThemeColor::Muted, crate::render::glyphs::METER_ON));
      }
    } else {
      spans.push(theme.fg_span(ThemeColor::Dim, crate::render::glyphs::METER_OFF));
    }
  }
  let used = crate::render::width::line_width(&spans);
  if used < square_slots {
    spans.push(Span::raw(" ".repeat(square_slots - used)));
  }
  spans
}

/// The selected model's catalog-reported display facts: valid values only,
/// formatted once and shared by layout sizing and rendering.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct MetricFacts {
  speed: Option<f64>,
  runtime: bool,
  intelligence: Option<f64>,
  context_window: u64,
  max_tokens: u64,
}

impl MetricFacts {
  pub(super) fn from_model(model: &Model, measured: Option<f64>) -> Self {
    let runtime = measured.is_some_and(|value| value.is_finite() && value > 0.0);
    Self {
      speed: measured
        .filter(|&value| value.is_finite() && value > 0.0)
        .or_else(|| {
          model
            .tps
            .map(JsNumber::as_f64)
            .filter(|&value| value.is_finite() && value > 0.0)
        }),
      runtime,
      intelligence: model
        .int
        .map(JsNumber::as_f64)
        .filter(|&value| value.is_finite() && value >= 0.0),
      context_window: model.context_window,
      max_tokens: model.max_tokens,
    }
  }

  pub(super) fn rows(&self) -> usize {
    1 + usize::from(self.speed.is_some()) + usize::from(self.intelligence.is_some())
  }

  fn lines(&self, theme: &Theme, wide: bool, icon: &str) -> Vec<Line> {
    let (context_label, speed_label, intelligence_label) = if wide {
      (
        format!(" {icon} Context "),
        " Speed ".to_string(),
        " IQ ".to_string(),
      )
    } else {
      (
        format!("{icon} Context: "),
        "Speed: ".to_string(),
        "IQ: ".to_string(),
      )
    };
    let mut lines = Vec::with_capacity(self.rows());
    lines.push(vec![
      theme.fg_span(ThemeColor::Muted, context_label),
      Span::raw(format!(
        "{} · max output {}",
        crate::status::chrome::format_token_count(self.context_window),
        crate::status::chrome::format_token_count(self.max_tokens)
      )),
    ]);
    if let Some(value) = self.speed {
      let number = if value >= 10.0 {
        rounded(value)
      } else {
        format!("{value:.1}")
      };
      lines.push(vec![
        theme.fg_span(ThemeColor::Muted, speed_label),
        Span::raw(format!(
          "~{number} tok/s ({})",
          if self.runtime { "runtime" } else { "catalog" }
        )),
      ]);
    }
    if let Some(value) = self.intelligence {
      lines.push(vec![
        theme.fg_span(ThemeColor::Muted, intelligence_label),
        Span::raw(rounded(value)),
      ]);
    }
    lines
  }
}

/// JavaScript `Math.round` parity for the non-negative catalog metrics: an
/// integral value prints without a fractional part, and zero has no sign.
fn rounded(value: f64) -> String {
  let rounded = value.round();
  if rounded == 0.0 {
    "0".to_string()
  } else {
    format!("{rounded}")
  }
}

/// The selected model's price detail block (TS `renderInlineModelDetails`).
fn detail_lines(theme: &Theme, width: usize, model: &Model, measured: Option<f64>) -> Vec<Line> {
  let price = |value: f64| -> String {
    if !value.is_finite() || value < 0.0 {
      return "--".to_string();
    }
    if value == 0.0 {
      return "$0".to_string();
    }
    let rounded = (value * 1000.0).round() / 1000.0;
    if rounded == 0.0 {
      return "<0.001".to_string();
    }
    format!("${rounded}")
  };
  let entries = [
    ("Input", price(model.cost.input.as_f64())),
    ("Cached input", price(model.cost.cache_read.as_f64())),
    ("Output", price(model.cost.output.as_f64())),
  ];
  let unit = theme.fg_span(ThemeColor::Muted, PRICE_UNIT_TEXT);
  let metrics = MetricFacts::from_model(model, measured);
  let wide = detail_is_wide(width);
  let mut lines: Vec<Line> = Vec::new();
  if wide {
    // Shrink the columns so the unit can trail the Output column.
    let column_width =
      PRICE_COLUMN_MIN_WIDTH.max((width.saturating_sub(2 + str_width(PRICE_UNIT_TEXT) + 1)) / 3);
    let mut headings = String::new();
    let mut values = String::new();
    for (label, value) in entries {
      let _ = write!(headings, "{label:<column_width$}");
      let _ = write!(values, "{value:<column_width$}");
    }
    let mut labels = vec![Span::raw(" "), theme.fg_span(ThemeColor::Muted, headings)];
    labels.push(Span::raw(" "));
    labels.push(unit);
    lines.push(vec![Span::raw(" ")]);
    lines.push(labels);
    lines.push(vec![Span::raw(" "), Span::raw(values)]);
    lines.extend(metrics.lines(theme, wide, provider_icon(&model.provider)));
    lines.push(vec![Span::raw(" ")]);
  } else {
    for (position, (label, value)) in entries.iter().enumerate() {
      let mut line = vec![
        theme.fg_span(ThemeColor::Muted, format!("{label}:")),
        Span::raw(format!(" {value}")),
      ];
      if position == entries.len() - 1 {
        line.push(Span::raw(" "));
        line.push(unit.clone());
      }
      lines.push(line);
    }
    lines.extend(metrics.lines(theme, wide, provider_icon(&model.provider)));
  }
  lines
    .into_iter()
    .map(|line| {
      let mut line = line;
      let used = crate::render::width::line_width(&line);
      if used < width {
        line.push(Span::raw(" ".repeat(width - used)));
      }
      crate::render::width::truncate_line(&line, width, crate::render::glyphs::ELLIPSIS)
    })
    .collect()
}

/// The trailing key hint (TS `ConfigurationMenuComponent.render`): the
/// model/effort navigation hint on wide panes, the select/close core below
/// 70 columns.
fn hint_line(theme: &Theme, width: usize, kb: &KeybindingsManager) -> Line {
  let select_key = kb.key_label_or("tui.select.confirm", "Enter");
  let close_key = kb.key_label_or("tui.select.cancel", "Esc");
  let hint = if width >= 70 {
    let navigate = format!(
      "{}/{}",
      kb.key_label_or("tui.select.up", crate::render::glyphs::KEY_UP),
      kb.key_label_or("tui.select.down", crate::render::glyphs::KEY_DOWN)
    );
    let effort = format!(
      "{}/{}",
      kb.key_label_or("tui.editor.cursorLeft", crate::render::glyphs::KEY_LEFT),
      kb.key_label_or("tui.editor.cursorRight", crate::render::glyphs::KEY_RIGHT)
    );
    format!(
      "{navigate} model - {effort} effort - Ctrl+R sort - {select_key} select - {close_key} close"
    )
  } else {
    format!("{select_key} select - {close_key} close")
  };
  hint_row(theme, width, &hint)
}
