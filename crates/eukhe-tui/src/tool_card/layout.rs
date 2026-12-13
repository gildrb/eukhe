//! Shared tool-card rows: element shapes more than one card lays out.

use serde_json::Value;

use super::diff::EditDiff;
use super::summary::{argument_rows, body_row, failed_output_rows, output_rows, SummaryRow};
use super::{bash, hidden_image_text, image_rows, ToolCallCard, ToolResultView};
use crate::chat::Detail;
use crate::element::{Element, Inline, Status};
use crate::theme::{Theme, ThemeColor};

/// A diff replaces text and stays open at every detail level.
pub(super) enum NativeBody<'a> {
    Text(&'a str),
    Diff(EditDiff<'a>),
    Bash {
        script: Option<&'a str>,
        output: &'a str,
    },
}

impl NativeBody<'_> {
    pub(super) fn column(
        self,
        card: &ToolCallCard,
        summary: SummaryRow<'_>,
        detail: Detail,
        theme: &Theme,
        width: usize,
        show_images: bool,
    ) -> Element {
        let failed = summary.status == Status::Error;
        let mut rows = vec![summary.element(width)];
        let output = match &self {
            Self::Text(output) | Self::Bash { output, .. } => *output,
            Self::Diff(diff) => {
                rows.extend(diff.elements(None, theme, width));
                ""
            }
        };
        let result = card.result.as_ref();
        if detail.tool_output_expanded() {
            let warning = match self {
                Self::Bash { script, .. } => {
                    bash::script_rows(&mut rows, script, output);
                    argument_rows(&mut rows, &card.args, &["script", "command"]);
                    result.and_then(bash::truncation_warning)
                }
                Self::Diff(_) | Self::Text(_) => {
                    argument_rows(&mut rows, &card.args, &[]);
                    None
                }
            };
            if !output.is_empty() {
                output_rows(&mut rows, output, output_role(failed), theme, width);
            }
            if let Some(warning) = warning {
                rows.push(body_row(vec![Inline::role(warning, ThemeColor::Warning)]));
            }
            rows.extend(images(result, show_images, theme));
        } else {
            if failed && !output.is_empty() {
                failed_output_rows(&mut rows, output, theme, width);
            }
            rows.extend(collapsed_images(result, show_images, theme));
        }
        Element::Column(rows)
    }
}

pub(super) fn output_role(failed: bool) -> ThemeColor {
    if failed {
        ThemeColor::Muted
    } else {
        ThemeColor::ToolOutput
    }
}

/// The image metadata rows below a card (see [`image_rows`]).
pub(super) fn images(
    result: Option<&ToolResultView>,
    show_images: bool,
    theme: &Theme,
) -> impl Iterator<Item = Element> {
    image_rows(result, show_images, theme)
        .into_iter()
        .map(Element::line)
}

/// A result's images under the one-row summary (the default detail,
/// where the output stays folded): images are content, not noise, so a
/// shown image keeps its metadata row and a hidden one its `[Image:
/// mime]` placeholder row (the text the expanded output carries).
fn collapsed_images(
    result: Option<&ToolResultView>,
    show_images: bool,
    theme: &Theme,
) -> Vec<Element> {
    if show_images {
        return images(result, show_images, theme).collect();
    }
    result
        .into_iter()
        .flat_map(|result| result.content.iter())
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("image"))
        .map(|block| {
            body_row(vec![Inline::role(
                hidden_image_text(block),
                ThemeColor::ToolOutput,
            )])
        })
        .collect()
}
