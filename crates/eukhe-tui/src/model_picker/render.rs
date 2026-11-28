//! The inline panel frame of the `/model` picker: bordered search field,
//! effort rows, scroll indicator, selection detail, key hint, one blank
//! line below the hint (the operator's 2026-09-24 spacing directive).
//! Geometry is the TS `ModelSelectorComponent` inline path (menu-panel.ts
//! primitives).

use eukhe_types::ai::{Model, ModelThinkingLevel};
use std::borrow::Cow;
use std::fmt::Write;

use super::{EffortLayout, ModelPicker};
use crate::keybindings::{format_key_text, KeybindingsManager};
use crate::menu_panel::{hint_row, menu_row, no_match_row, scroll_row, search_field_lines};
use crate::model_labels as labels;
use crate::theme::{Theme, ThemeColor};
use crate::width::str_width;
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
    picker.set_render_width(width);
    picker.set_visible_items(picker.list_layout());

    // TS model-selector v0.9.7: the headerHelpContainer (the scope row,
    // :794-807) mounts before the search input, so the scope row renders
    // ABOVE the search field -- one leading space on the row, the active
    // side accented, then the dim toggle key and muted description,
    // truncated with "...".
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
            muted(crate::glyphs::SEP),
        ];
        if let Some(key) = kb
            .first_key("app.model.toggleScope")
            .as_deref()
            .map(crate::keybindings::format_key_text)
        {
            line.push(theme.fg_span(ThemeColor::Dim, key));
            line.push(muted(" scope (all/scoped)"));
        }
        lines.push(crate::width::truncate_line(
            &line,
            width,
            crate::glyphs::ELLIPSIS,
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
    let effort_layout = picker.effort_layout(start, end);
    let window: Vec<(usize, usize)> = (start..end)
        .filter_map(|index| Some((index, picker.filtered_index(index)?)))
        .filter(|(_, model_index)| picker.model_at(*model_index).is_some())
        .collect();
    let window_labels: Vec<&str> = window
        .iter()
        .map(|(_, model_index)| picker.label_at(*model_index))
        .collect();
    let shared = labels::shared_prefixes(&window_labels);
    for ((index, model_index), (label, shared)) in
        window.iter().zip(window_labels.iter().zip(shared))
    {
        let Some(model) = picker.model_at(*model_index) else {
            continue;
        };
        let row = Row {
            label,
            shared,
            selected: *index == picker.selected_index(),
        };
        let (primary, trailing_shown) =
            row_primary(picker, theme, model, &row, effort_layout, width);
        let trailing = match trailing_shown {
            Trailing::Shown => picker.trailing_segments(model),
            Trailing::Hidden => Vec::new(),
        };
        let trailing_refs: Vec<crate::menu_panel::MenuSegment> = trailing
            .iter()
            .map(|segment| crate::menu_panel::MenuSegment::muted(segment))
            .collect();
        lines.push(menu_row(
            theme,
            width,
            primary,
            &trailing_refs,
            row.selected,
        ));
    }

    let filtered_len = picker.filtered_len();
    // The scroll indicator shows the selection's position in the full list.
    if start > 0 || end < filtered_len {
        lines.push(scroll_row(
            theme,
            width,
            picker.selected_index() + 1,
            filtered_len,
        ));
    }

    if filtered_len == 0 {
        lines.push(no_match_row(theme, width, "No matching models"));
    } else if let Some(model) = picker.selected_model().cloned() {
        if picker.detail_rows() > 0 {
            lines.extend(detail_lines(theme, width, &model));
        }
    }

    lines.push(hint_line(theme, width, kb));
    // One blank line of spacing below the shortcuts (the operator's
    // 2026-09-24 directive on the `/model` view: the hint is the
    // frame's last content row, a single blank rides under it -- never
    // a rule).
    lines.push(Vec::new());
    lines
}

/// Whether a row shows its trailing segments: the selected row gives them
/// up when its full name needs their columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trailing {
    Shown,
    Hidden,
}

/// One listed row's facts: its label, the graphemes the label shares with
/// the most similar other visible label ([`labels::shared_prefixes`]), and
/// whether the row is selected.
struct Row<'a> {
    label: &'a str,
    shared: usize,
    selected: bool,
}

/// The primary cell of one row: the model's label, or the label with the
/// inline effort cluster (arrows, squares, level label) when the window
/// fits it. A label wider than its column is cut so the visible rows still
/// differ ([`labels::cut_label`]); the selected row shows its label whole
/// when the row has the room, taking the trailing segments' columns for
/// it.
fn row_primary(
    picker: &ModelPicker,
    theme: &Theme,
    model: &Model,
    row: &Row<'_>,
    layout: EffortLayout,
    width: usize,
) -> (Line, Trailing) {
    let label_width = str_width(row.label);
    // The row inside the marker column.
    let inner = width.saturating_sub(2).max(1);
    let levels = picker.selectable_levels(model);
    let effort = picker.effort_of(model);
    let Some(effort) = effort.filter(|_| layout.show_cluster && !levels.is_empty()) else {
        if label_width <= layout.name_room {
            return (vec![Span::raw(row.label.to_string())], Trailing::Shown);
        }
        if row.selected {
            let name = labels::cut_label(row.label, row.shared, inner);
            return (vec![Span::raw(name)], Trailing::Hidden);
        }
        let name = labels::cut_label(row.label, row.shared, layout.name_room);
        return (vec![Span::raw(name)], Trailing::Shown);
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
    if row.selected {
        primary.push(theme.fg_span(ThemeColor::Dim, crate::glyphs::LEFT));
    } else {
        primary.push(Span::raw(" "));
    }
    primary.push(Span::raw(" "));
    primary.extend(effort_square_spans(
        theme,
        levels,
        effort,
        layout.square_slots,
        row.selected,
    ));
    primary.push(Span::raw(" "));
    if row.selected {
        primary.push(theme.fg_span(ThemeColor::Dim, crate::glyphs::RIGHT));
    } else {
        primary.push(Span::raw(" "));
    }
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
    text: Cow<'a, str>,
    trailing: Trailing,
    /// The row shows the level label after the squares.
    show_label: bool,
}

/// A label that fits the name column fills it. The selected row widens
/// past the column into the trailing segments' columns, and gives up its
/// level label (the squares still show the level) when that lets the
/// whole label show. Any other label is cut to the column.
fn cluster_row_name<'a>(row: &Row<'a>, layout: EffortLayout, inner: usize) -> RowName<'a> {
    let cut = |room: usize| labels::cut_label(row.label, row.shared, room);
    let label_width = str_width(row.label);
    let in_column = |text: Cow<'a, str>| -> RowName<'a> {
        RowName {
            text: match text {
                Cow::Borrowed(text) => pad_to(text, layout.name_column),
                Cow::Owned(mut text) => {
                    pad_owned(&mut text, layout.name_column);
                    Cow::Owned(text)
                }
            },
            trailing: Trailing::Shown,
            show_label: layout.show_label,
        }
    };
    // The name's room beside the cluster, one space between them.
    let room = |with_level: bool| {
        let level = if with_level { layout.label_width } else { 0 };
        inner.saturating_sub(6 + layout.square_slots + level + 1)
    };
    let show_label = layout.show_label && (room(true) >= label_width || room(false) < label_width);
    if row.selected && room(show_label) > layout.name_column {
        return RowName {
            text: cut(room(show_label)),
            trailing: Trailing::Hidden,
            show_label,
        };
    }
    in_column(cut(layout.name_column))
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
    let on_levels: Vec<ModelThinkingLevel> = levels
        .iter()
        .copied()
        .filter(|level| *level != ModelThinkingLevel::Off)
        .collect();
    if on_levels.is_empty() {
        return Vec::new();
    }
    let filled = if effort == ModelThinkingLevel::Off {
        0
    } else {
        on_levels
            .iter()
            .position(|level| *level == effort)
            .map_or(0, |position| position + 1)
    };
    let mut spans: Line = Vec::with_capacity(on_levels.len() + 1);
    for (index, rung) in theme.effort_ramp(on_levels.len()).enumerate() {
        if index < filled {
            // Filled squares: the effort ramp on the selected row, muted
            // elsewhere.
            if selected {
                spans.push(Span::styled(crate::glyphs::METER_ON.to_string(), rung));
            } else {
                spans.push(theme.fg_span(ThemeColor::Muted, crate::glyphs::METER_ON));
            }
        } else {
            spans.push(theme.fg_span(ThemeColor::Dim, crate::glyphs::METER_OFF));
        }
    }
    let used: usize = spans.iter().map(|span| str_width(&span.content)).sum();
    if used < square_slots {
        spans.push(Span::raw(" ".repeat(square_slots - used)));
    }
    spans
}

/// The selected model's price detail block (TS `renderInlineModelDetails`).
fn detail_lines(theme: &Theme, width: usize, model: &Model) -> Vec<Line> {
    let price = |value: Option<f64>| -> String {
        let Some(value) = value else {
            return "--".to_string();
        };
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
        ("Input", price(Some(model.cost.input.as_f64()))),
        ("Cached input", price(Some(model.cost.cache_read.as_f64()))),
        ("Output", price(Some(model.cost.output.as_f64()))),
    ];
    let unit = theme.fg_span(ThemeColor::Muted, PRICE_UNIT_TEXT);
    let mut lines: Vec<Line> = Vec::new();
    if width >= 58 {
        // Shrink the columns so the unit can trail the Output column.
        let column_width = PRICE_COLUMN_MIN_WIDTH
            .max((width.saturating_sub(2 + str_width(PRICE_UNIT_TEXT) + 1)) / 3);
        let row = |index: usize| -> String {
            entries
                .iter()
                .fold(String::new(), |mut output, (label, value)| {
                    let cell = if index == 0 {
                        (*label).to_string()
                    } else {
                        value.clone()
                    };
                    let pad = column_width.saturating_sub(cell.chars().count());
                    let _ = write!(output, "{cell}{}", " ".repeat(pad));
                    output
                })
        };
        let mut labels = vec![Span::raw(" "), theme.fg_span(ThemeColor::Muted, row(0))];
        labels.push(Span::raw(" "));
        labels.push(unit);
        lines.push(vec![Span::raw(" ")]);
        lines.push(labels);
        lines.push(vec![Span::raw(" "), Span::raw(row(1))]);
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
    }
    lines
        .into_iter()
        .map(|line| {
            let mut line = line;
            let used: usize = line.iter().map(|span| str_width(&span.content)).sum();
            if used < width {
                line.push(Span::raw(" ".repeat(width - used)));
            }
            crate::width::truncate_line(&line, width, crate::glyphs::ELLIPSIS)
        })
        .collect()
}

/// The trailing key hint (TS `ConfigurationMenuComponent.render`): the
/// model/effort navigation hint on wide panes, the select/close core below
/// 70 columns.
fn hint_line(theme: &Theme, width: usize, kb: &KeybindingsManager) -> Line {
    let select_key = kb
        .first_key("tui.select.confirm")
        .map_or_else(|| "Enter".to_string(), |key| format_key_text(&key));
    let close_key = kb
        .first_key("tui.select.cancel")
        .map_or_else(|| "Esc".to_string(), |key| format_key_text(&key));
    let hint = if width >= 70 {
        let navigate = format!(
            "{}/{}",
            kb.first_key("tui.select.up").map_or_else(
                || crate::glyphs::KEY_UP.to_string(),
                |key| format_key_text(&key)
            ),
            kb.first_key("tui.select.down").map_or_else(
                || crate::glyphs::KEY_DOWN.to_string(),
                |key| format_key_text(&key)
            )
        );
        let effort = format!(
            "{}/{}",
            kb.first_key("tui.editor.cursorLeft").map_or_else(
                || crate::glyphs::KEY_LEFT.to_string(),
                |key| format_key_text(&key)
            ),
            kb.first_key("tui.editor.cursorRight").map_or_else(
                || crate::glyphs::KEY_RIGHT.to_string(),
                |key| format_key_text(&key)
            )
        );
        format!("{navigate} model - {effort} effort - {select_key} select - {close_key} close")
    } else {
        format!("{select_key} select - {close_key} close")
    };
    hint_row(theme, width, &hint)
}

/// `text` padded with spaces to `width` columns; a text that already
/// fills or overflows the column borrows.
fn pad_to(text: &str, width: usize) -> Cow<'_, str> {
    let pad = width.saturating_sub(str_width(text));
    if pad == 0 {
        return Cow::Borrowed(text);
    }
    Cow::Owned(format!("{text}{}", " ".repeat(pad)))
}

/// Pad an already-owned text with spaces to `width` columns.
fn pad_owned(text: &mut String, width: usize) {
    let pad = width.saturating_sub(str_width(text));
    for _ in 0..pad {
        text.push(' ');
    }
}

#[cfg(test)]
mod tests {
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
}
