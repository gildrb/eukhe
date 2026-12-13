//! The `python` tool-call card, a port of the TS `ipython-cell.ts`:
//! a fixed collapsed summary line (marker, language, preview, line counts,
//! duration, error name) plus, in the expanded conversation-detail mode,
//! the full cell source and its output below. The top line never changes
//! with expansion, so toggling detail never shifts the layout.

mod output;

use output::CellOutput;
use serde_json::Value;

use super::ipython_details::{
    format_duration, is_agent_message_receipt, parse_sent_agent_message, read_background_shell,
    read_job, BackgroundShell, IpythonDetails, IpythonError,
};
use super::layout::images;
use super::summary::{SummaryParts, MARGIN};
use super::{highlight, ToolCallCard};
use crate::chat::Detail;
use crate::code_preview::{
    parse_ipython_bash_cell, preview_bash_command, preview_ipython_code, python_statement_lines,
    CodePreviewLanguage,
};
use crate::custom_message::AgentMessageDirection;
use crate::element::{self, Element, Fit, Inline, Status, Tick};
use crate::error_summary::{normalize_error_details, summarize_error_details};
use crate::theme::{Theme, ThemeColor};
use crate::width::str_width;
use crate::Line;

/// The output continuation indent (TS `OUTPUT_INDENT`).
const OUTPUT_INDENT: &str = "   ";

/// Both the footer and the card use the same parsed execution and shell
/// override. A partial cell can display a shell without taking its status.
struct Cell<'a> {
    card: &'a ToolCallCard,
    code: &'a str,
    details: IpythonDetails,
    background: Option<BackgroundShell>,
}

impl<'a> Cell<'a> {
    fn new(card: &'a ToolCallCard) -> Self {
        let code = card.args["code"].as_str().unwrap_or_default().trim_end();
        let raw = card.result.as_ref().map_or(&Value::Null, |r| &r.details);
        Self {
            card,
            code,
            details: IpythonDetails::parse(raw),
            background: read_background_shell(code, raw),
        }
    }

    fn is_error(&self) -> bool {
        self.card.result.as_ref().is_some_and(|r| r.is_error)
            || self.details.status.as_deref() == Some("error")
    }

    /// The cell status (TS `statusKind`).
    fn status(&self) -> Status {
        let card = self.card;
        if let (false, Some(background)) = (card.result_partial, &self.background) {
            return match background.exit_code {
                Some(0) => Status::Done,
                Some(_) => Status::Error,
                None => Status::Running,
            };
        }
        if self.is_error() {
            return Status::Error;
        }
        let details = &self.details;
        if details.status.as_deref() == Some("aborted") {
            return Status::Aborted;
        }
        if card.result_partial {
            return Status::Running;
        }
        if card.started
            || details.status.is_some()
            || details.error.is_some()
            || !details.sent_agent_messages.is_empty()
            || card.result.as_ref().is_some_and(|r| !r.content.is_empty())
        {
            Status::Done
        } else {
            Status::Queued
        }
    }
}

/// The settled cell's `x`: the status mark [`render`] draws.
pub(super) fn failed(card: &ToolCallCard) -> bool {
    Cell::new(card).status() == Status::Error
}

/// Render the python cell card: the fixed summary line, then the expanded
/// code and output rows when conversation detail is `all`.
#[must_use]
pub fn render(
    card: &ToolCallCard,
    frame: usize,
    detail: Detail,
    theme: &Theme,
    width: usize,
    show_images: bool,
) -> Vec<Line> {
    let cell = Cell::new(card);
    let output = CellOutput::new(&cell);
    let bash = parse_ipython_bash_cell(cell.code);
    let body = bash.as_ref().map_or(cell.code, |cell| cell.body.as_str());
    let input = body.lines().filter(|line| !line.trim().is_empty()).count();

    // The top line is identical collapsed or expanded, so detail toggles
    // never shift the layout or indentation.
    let mut rows = vec![collapsed_line(
        &cell,
        input,
        output.visible_lines,
        bash.is_some(),
    )];
    // TS renders the sent-message receipt rows below the code (and below
    // the diff rows, which this card does not render) even when the cell
    // is collapsed; the body opens up only when expanded.
    let expanded = detail.tool_output_expanded();
    if expanded {
        render_code(&mut rows, cell.code, bash.is_some(), theme);
    }
    render_sent_agent_messages(&mut rows, &cell.details, expanded, theme, width);
    if expanded {
        output.render(&cell, &mut rows, show_images);
        // Image blocks render below the card when shown (TS the
        // `N images rendered below` note refers to these rows, which
        // `tool-execution.ts` adds for every tool shell).
        rows.extend(images(card.result.as_ref(), show_images, theme));
    }
    element::render(&Element::Column(rows), theme, width, Tick(frame))
}

/// The fixed marker + summary line (TS `collapsedLine`).
fn collapsed_line(cell: &Cell<'_>, input: usize, output: usize, is_bash_cell: bool) -> Element {
    let details = &cell.details;
    let card = cell.card;
    let dominant = details
        .bash_commands
        .as_ref()
        .filter(|bash| bash.lines * BASH_DOMINANCE_DIVISOR >= input);
    let preview = dominant.map_or_else(
        || preview_ipython_code(cell.code),
        |bash| preview_bash_command(&bash.first),
    );
    let language_label = match preview.language {
        CodePreviewLanguage::Bash => "bash",
        CodePreviewLanguage::Python if dominant.is_some() => "bash",
        CodePreviewLanguage::Python if is_bash_cell => "bash - python",
        CodePreviewLanguage::Python => "python",
    };
    let mut parts = SummaryParts::new(cell.status(), language_label);
    if !preview.text.is_empty() {
        parts.push(preview.text, ThemeColor::Dim);
    } else if dominant.is_none() && !card.started {
        parts.push("waiting for code".to_string(), ThemeColor::Dim);
    }
    if let Some(bash) = dominant.filter(|bash| bash.count > 1) {
        parts.push(format!("+{} more", bash.count - 1), ThemeColor::Dim);
    }
    if let Some(counts) = line_counts(input, output) {
        parts.push(counts, ThemeColor::Dim);
    }
    if let Some(job) = job_part(card, details) {
        parts.push(job, ThemeColor::Muted);
    }
    if let Some(duration) = details.duration_ms {
        let label = if cell.background.is_some() {
            format!("cell {}", format_duration(duration))
        } else {
            format_duration(duration)
        };
        parts.push(label, ThemeColor::Dim);
    }
    if let (false, Some(ename)) = (card.result_partial, &details.error_ename) {
        parts.push(ename.clone(), ThemeColor::Error);
    }
    if let Some(exit_code) = cell
        .background
        .as_ref()
        .and_then(|shell| shell.exit_code)
        .filter(|&code| code != 0)
    {
        parts.push(format!("exit {exit_code}"), ThemeColor::Error);
    }
    parts.element()
}

/// The job the cell's call names on its summary line: `job <id>` once the
/// cell detached into it, `waiting on <id>` while the call waits on
/// another cell's job.
fn job_part(card: &ToolCallCard, details: &IpythonDetails) -> Option<String> {
    let job = details.job.as_ref()?;
    match (details.status.as_deref(), card.result_partial) {
        (Some("detached"), false) => Some(format!("job {}", job.id)),
        (Some("waiting"), true) => Some(format!("waiting on {}", job.id)),
        (Some(_) | None, true | false) => None,
    }
}

/// The job a running `python` call waits on (its live details' `waiting`
/// status: the kernel is held by that detached cell).
#[must_use]
pub fn waited_job(card: &ToolCallCard) -> Option<eukhe_types::daemon::WaitingJob> {
    let result = card
        .result
        .as_ref()
        .filter(|_| card.result_partial && card.name.is_python())?;
    if result.details["status"].as_str() != Some("waiting") {
        return None;
    }
    read_job(&result.details["job"])
}

/// A cell renders as bash when its executed `bash()` lines are at least
/// `1/BASH_DOMINANCE_DIVISOR` of the cell's non-blank lines. 2 means the bash
/// lines are at least as many as the remaining Python lines (B >= P - B):
/// literal commands also appear in the cell source, so P - B estimates
/// the non-bash Python.
const BASH_DOMINANCE_DIVISOR: usize = 2;

/// `^in vout lines` (TS `lineCounts`): non-empty input
/// lines, output lines of the result text.
fn line_counts(input: usize, output: usize) -> Option<String> {
    let mut segments: Vec<String> = Vec::new();
    if input > 0 {
        segments.push(format!("{} {input}", crate::glyphs::UP));
    }
    if output > 0 {
        segments.push(format!("{} {output}", crate::glyphs::DOWN));
    }
    if segments.is_empty() {
        None
    } else {
        Some(format!("{} lines", segments.join(" ")))
    }
}

/// `True` when the line is a magic `!command` line (TS `MAGIC_LINE_PATTERN`).
fn is_magic_line(statement: &str) -> bool {
    statement.trim_start().starts_with('!')
}

/// The expanded source rows (TS `renderCode`): the first line guttered
/// `BRANCH`, continuation lines indented; bash cells and magic
/// lines render in bashMode, python lines syntax highlighted.
fn render_code(rows: &mut Vec<Element>, code: &str, is_bash_cell: bool, theme: &Theme) {
    let branch = || vec![Inline::role(crate::glyphs::BRANCH, ThemeColor::Dim)];
    if code.is_empty() {
        rows.push(wrapped(
            branch(),
            vec![Inline::role("waiting for code", ThemeColor::Muted)],
        ));
        return;
    }
    let mut highlighted = if is_bash_cell {
        Vec::new()
    } else {
        highlight::highlight_python(code, &highlight::SyntaxPalette::from_theme(theme))
    }
    .into_iter();
    let statements = python_statement_lines(code);
    for (index, raw_line) in code.split('\n').enumerate() {
        let gutter = if index == 0 {
            branch()
        } else {
            vec![Inline::plain(OUTPUT_INDENT)]
        };
        let highlighted_line = highlighted.next();
        let statement = statements.get(index).map_or("", String::as_str);
        let magic = is_magic_line(statement) || parse_ipython_bash_cell(statement).is_some();
        let body: Vec<Inline> = if is_bash_cell || magic {
            vec![Inline::role(raw_line, ThemeColor::BashMode)]
        } else {
            highlighted_line.map_or_else(
                || vec![Inline::role(raw_line, ThemeColor::MdCodeBlock)],
                |line| line.into_iter().map(Inline::from).collect(),
            )
        };
        let body = if body.is_empty() {
            vec![Inline::plain(" ")]
        } else {
            body
        };
        rows.push(wrapped(gutter, body));
    }
}

/// TS `renderSentAgentMessages`: one summary row per sent receipt below
/// the code (blank-separated when expanded), the `BRANCH`-guttered body only
/// in the expanded view. The summary carries no body preview (the TS
/// sent rows are the receipt summary alone).
fn render_sent_agent_messages(
    rows: &mut Vec<Element>,
    details: &IpythonDetails,
    expanded: bool,
    theme: &Theme,
    width: usize,
) {
    for sent in details
        .sent_agent_messages
        .iter()
        .filter_map(parse_sent_agent_message)
    {
        if expanded {
            rows.push(Element::blank());
        }
        let direction = if sent.delivered {
            AgentMessageDirection::Sent
        } else {
            AgentMessageDirection::Queued
        };
        // TS: truncateToWidth(summary, max(1, width - 1), "...") then the
        // one-space `addPlain` margin.
        let summary = crate::custom_message::render::agent_message_summary_line(
            direction,
            &sent.counterpart,
            theme,
        );
        rows.push(Element::Inset {
            left: MARGIN,
            child: Box::new(Element::text(
                Fit::Ellipsis,
                summary.into_iter().map(Inline::from).collect(),
            )),
        });
        if expanded {
            // The body carries its own one-column margin; the rest of the
            // card's margin moves it under the summary.
            let shift = MARGIN - 1;
            rows.extend(
                crate::custom_message::render::agent_message_body(
                    &sent.message,
                    theme,
                    width.saturating_sub(shift),
                )
                .into_iter()
                .map(|line| Element::Inset {
                    left: shift,
                    child: Box::new(Element::line(line)),
                }),
            );
        }
    }
}

/// One indented card row (TS `addWrapped`): the first wrapped row carries
/// `gutter`, continuation rows the matching indent, all after the card's
/// margin; each row is cut at the width so a narrow pane cannot overflow.
fn wrapped(gutter: Vec<Inline>, body: Vec<Inline>) -> Element {
    Element::Inset {
        left: MARGIN,
        child: Box::new(Element::Row { gutter, body }),
    }
}

#[cfg(test)]
mod tests;
