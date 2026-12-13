//! Expanded cell output; painting and counting share the same output decisions.

use super::super::layout::output_role;
use super::{
    is_agent_message_receipt, normalize_error_details, str_width, summarize_error_details, wrapped,
    Cell, Element, Inline, IpythonError, ThemeColor, OUTPUT_INDENT,
};

/// Count raw output, not the normalized text painted in the expanded
/// card. A sent-message receipt contributes no lines, but a traceback
/// still takes precedence over receipt suppression.
pub(super) struct CellOutput {
    text: String,
    pub(super) visible_lines: usize,
}

impl CellOutput {
    pub(super) fn new(cell: &Cell<'_>) -> Self {
        let text = cell.card.result.as_ref().map_or_default(|result| {
            result
                .content
                .iter()
                .filter(|block| block["type"].as_str() == Some("text"))
                .map(|block| block["text"].as_str().unwrap_or_default())
                .collect::<Vec<_>>()
                .join("\n")
        });
        let visible_lines =
            if is_agent_message_receipt(Some(&text), &cell.details.sent_agent_messages) {
                0
            } else {
                text.trim().lines().count()
            };
        Self {
            text,
            visible_lines,
        }
    }

    /// The expanded output rows (TS `renderOutput`).
    pub(super) fn render(&self, cell: &Cell<'_>, rows: &mut Vec<Element>, show_images: bool) {
        let card = cell.card;
        let details = &cell.details;
        let image_count = card
            .result
            .iter()
            .flat_map(|result| &result.content)
            .filter(|block| block["type"].as_str() == Some("image"))
            .count();
        let text = normalize_error_details(&self.text);
        let traceback = if cell.is_error() {
            split_traceback(&text, details.error_ename.as_deref())
        } else {
            None
        };

        // The first actual row owns both the code gap and the output marker.
        let start = rows.len();
        let mut section = |text: &str, role: ThemeColor| {
            for line in text.split('\n') {
                let gutter = if rows.len() == start {
                    if !cell.code.is_empty() {
                        rows.push(Element::blank());
                    }
                    vec![Inline::role(
                        format!(" {} ", crate::glyphs::POINTER),
                        ThemeColor::Dim,
                    )]
                } else {
                    vec![Inline::plain(OUTPUT_INDENT)]
                };
                // Blank rows render one styled space (TS `theme.fg(color, line || " ")`).
                let line = if line.is_empty() { " " } else { line };
                rows.push(wrapped(gutter, vec![Inline::role(line, role)]));
            }
        };

        // A traceback supplies both sections and supersedes the structured
        // error. Without it only the wire error flag mutes ordinary output.
        let summary;
        let (output, error) = if let Some((before, trace)) = traceback {
            let output = (!before.is_empty()).then_some((before, ThemeColor::ToolOutput));
            (output, Some(trace))
        } else {
            let output = (self.visible_lines > 0).then(|| {
                let failed = card.result.as_ref().is_some_and(|r| r.is_error);
                (text.as_str(), output_role(failed))
            });
            summary = details.error.as_ref().map(format_ipython_error_summary);
            (output, summary.as_deref())
        };
        if let Some((text, role)) = output {
            section(text, role);
        } else if card.result_partial {
            section("waiting for output...", ThemeColor::Muted);
        } else if error.is_none()
            && details.sent_agent_messages.is_empty()
            && card.started
            && image_count == 0
        {
            section("no output", ThemeColor::Muted);
        }
        if let Some(error) = error {
            section(error, ThemeColor::Muted);
        }
        if image_count > 0 {
            let noun = if image_count == 1 { "image" } else { "images" };
            let state = if show_images {
                "rendered below"
            } else {
                "hidden"
            };
            section(&format!("{image_count} {noun} {state}"), ThemeColor::Muted);
        }
    }
}

/// `splitTraceback`: the lines before the traceback opener are ordinary
/// output; the rest is the traceback proper.
fn split_traceback<'a>(text: &'a str, error_name: Option<&str>) -> Option<(&'a str, &'a str)> {
    let mut offset = 0;
    let mut fallback = None;
    for line in text.split_inclusive('\n') {
        if line.contains("Traceback (most recent call last):") {
            return Some((text[..offset].trim_end(), text[offset..].trim()));
        }
        if fallback.is_none()
            && error_name
                .and_then(|name| line.trim_start().strip_prefix(name))
                .is_some_and(|rest| rest.starts_with(':'))
        {
            fallback = Some((text[..offset].trim_end(), text[offset..].trim()));
        }
        offset += line.len();
    }
    fallback
}

/// The error summary line for a cell that failed without a traceback (TS
/// `formatIpythonErrorSummary`).
fn format_ipython_error_summary(error: &IpythonError) -> String {
    let normalized_value = normalize_error_details(&error.evalue);
    let value = summarize_error_details(&normalized_value);
    if value != "Error" && str_width(&value) <= 48 {
        format!("{}: {value}", error.ename)
    } else {
        error.ename.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_traceback_parts() {
        let (output, traceback) = split_traceback(
            "before\nTraceback (most recent call last):\n  File x\nValueError: boom",
            None,
        )
        .unwrap();
        assert_eq!(output, "before");
        assert!(traceback.starts_with("Traceback"));
        assert!(traceback.ends_with("boom"));
    }
}
