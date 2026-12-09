//! Custom-message row rendering: each component's row geometry and theme
//! colors, ported from the TS interactive components (`agent-message.ts`,
//! `injected-prompt-message.ts`, `shell-completion.ts`, `custom-message.ts`,
//! `skill-invocation-message.ts`;
//! `expandable-event-message.ts` + `refinement-outcome-message.ts` live in
//! the sibling `refinement` module, `compaction-outcome-message.ts` renders
//! through the chat status rows).

use super::{
    AgentMessageDirection, AgentMessageRow, CustomPanelRow, ShellCompletionRow, AGENT_MESSAGE_LABEL,
};
use crate::chat::Detail;
use crate::style::Style;
use crate::theme::{Theme, ThemeColor};
use crate::width::{pad_line, str_width, truncate_line, wrap_line, wrap_text};
use crate::{Line, Span};
use eukhe_types::job::BashStopper;

/// One blank row (`Spacer(1)`).
pub(crate) fn spacer() -> Line {
    Vec::new()
}

/// The markdown style of a custom-message body: the theme defaults with
/// `body_color` as the body foreground.
pub(super) fn markdown_style(
    body_color: ThemeColor,
    theme: &Theme,
) -> crate::markdown::MarkdownStyle {
    let mut md = crate::markdown::MarkdownStyle::from_theme(theme);
    md.body = theme.fg_style(body_color);
    md
}

/// The agent-message body width: the margin and gutter columns off.
fn agent_body_width(width: usize) -> usize {
    width.max(1).saturating_sub(4).max(1)
}

/// TS `customMessageLabel`: the bold `[<name>]` label in
/// `customMessageLabel` -- the shared header label of the skill card and
/// the generic custom panel.
pub(crate) fn custom_message_label(name: &str, theme: &Theme) -> Span {
    Span::styled(
        format!("[{name}]"),
        theme
            .fg_style(ThemeColor::CustomMessageLabel)
            .add_modifier(crate::style::Modifier::BOLD),
    )
}

/// A `Text(spans, 1, 0)` row set: content wrapped at `width - 2`, one margin
/// column, padded to the full width with the default style.
pub(crate) fn text_rows(spans: &Line, width: usize) -> Vec<Line> {
    let content_width = width.saturating_sub(2).max(1);
    let flat: String = spans.iter().map(|s| s.content.as_str()).collect();
    if flat.trim().is_empty() {
        return Vec::new();
    }
    wrap_line(spans, content_width)
        .into_iter()
        .map(|wrapped| {
            let mut row: Line = vec![Span::raw(" ")];
            row.extend(wrapped);
            pad_line(row, width)
        })
        .collect()
}

/// TS `agentMessageSummaryLine` (`* <label> * <participant>`) with the
/// operator's sanctioned divergences: the row's icon is the `mail` mail
/// envelope (Kevin directive 2026-09-24 -- the a2a rows read as agent
/// mail; the TS side is expected to adopt the same glyph) rendered green
/// (the operator's 2026-09-24 directive: "mail envelope glyph GREEN not
/// purple") -- the Success color, the palette's green. The label is the
/// shared `Agent message` and the participant renders the viewer-relative
/// arrow plus the counterpart agent's name (the operator's 2026-09-25
/// arrow directive: "down for received and up for sent/queued ... Display
/// only `Agent message` + arrow + counterpart agent name"): the arrow
/// comes from the row's actual direction -- `up` on sent and queued rows
/// (this chat's outgoing mail), `down` on received ones (incoming) -- never
/// parsed out of a participant or body string, and the direction word,
/// the relationship word, and the body preview never render (the TS
/// header carries no preview either).
pub(crate) fn agent_message_summary_line(
    direction: AgentMessageDirection,
    counterpart: &str,
    theme: &Theme,
) -> Line {
    let arrow = match direction {
        AgentMessageDirection::Received => crate::glyphs::DOWN,
        AgentMessageDirection::Sent | AgentMessageDirection::Queued => crate::glyphs::UP,
    };
    vec![
        Span::styled(
            crate::glyphs::MAIL.to_string(),
            theme.fg_style(ThemeColor::Success),
        ),
        Span::raw(" "),
        Span::styled(
            AGENT_MESSAGE_LABEL.to_string(),
            theme.fg_style(ThemeColor::Muted),
        ),
        Span::styled(
            crate::glyphs::SEP.to_string(),
            theme.fg_style(ThemeColor::Dim),
        ),
        Span::styled(
            format!("{arrow} {counterpart}"),
            theme.fg_style(ThemeColor::Dim),
        ),
    ]
}

/// The received agent-message rows (TS `AgentMessageComponent`): a leading
/// blank (spacing-driven), the summary header (no body preview -- the
/// collapsed row is the summary alone), and the `BRANCH`-guttered body when
/// expanded. A forward from main (`row.forward`) names its kind and always
/// shows its body: the user sees exactly what went to the worker.
pub(crate) fn render_agent_message(
    row: &AgentMessageRow,
    detail: Detail,
    theme: &Theme,
    width: usize,
    leading: bool,
) -> Vec<Line> {
    let mut out = Vec::new();
    if leading {
        out.push(spacer());
    }
    if let Some(forward) = &row.forward {
        out.extend(text_rows(
            &forward_summary_line(forward, &row.counterpart, theme),
            width,
        ));
        out.extend(agent_message_body(&forward.body(), theme, width));
    } else {
        let header = agent_message_summary_line(row.direction, &row.counterpart, theme);
        out.extend(text_rows(&header, width));
        if detail.tool_output_expanded() {
            out.extend(agent_message_body(&row.message, theme, width));
        }
    }
    out
}

/// `mail Context from you - down main`: a forward's header (the kind in
/// the warning color for a redirect, the accent otherwise).
pub(crate) fn forward_summary_line(
    forward: &crate::custom_message::forward::Forward,
    counterpart: &str,
    theme: &Theme,
) -> Line {
    let kind_color = match forward.kind {
        crate::custom_message::forward::ForwardKind::Redirect => ThemeColor::Warning,
        crate::custom_message::forward::ForwardKind::Task
        | crate::custom_message::forward::ForwardKind::Context => ThemeColor::Accent,
    };
    vec![
        Span::styled(
            crate::glyphs::MAIL.to_string(),
            theme.fg_style(ThemeColor::Success),
        ),
        Span::raw(" "),
        Span::styled(forward.kind.label(), theme.fg_style(kind_color)),
        Span::styled(" from you", theme.fg_style(ThemeColor::Muted)),
        Span::styled(crate::glyphs::SEP, theme.fg_style(ThemeColor::Dim)),
        Span::styled(
            format!("{} {counterpart}", crate::glyphs::DOWN),
            theme.fg_style(ThemeColor::Dim),
        ),
    ]
}

/// TS `agentMessageBodyLines`: each source line wraps at `width - 4`, the
/// first rendered line carries the branch (`BRANCH`) gutter, the rest three spaces, all
/// in `customMessageText`, truncated to the width.
pub(crate) fn agent_message_body(message: &str, theme: &Theme, width: usize) -> Vec<Line> {
    let safe_width = width.max(1);
    let text_width = agent_body_width(width);
    let body = theme.fg_style(ThemeColor::CustomMessageText);
    let mut lines: Vec<Line> = Vec::new();
    for source in message.split('\n') {
        let wrapped = wrap_text(source, text_width);
        for line in wrapped {
            lines.push(line);
        }
    }
    if lines.is_empty() {
        lines.push(Vec::new());
    }
    let dim = theme.fg_style(ThemeColor::Dim);
    lines
        .into_iter()
        .enumerate()
        .map(|(index, line)| {
            // TS: the first rendered line carries the dim branch (`BRANCH`) gutter,
            // continuation lines three unstyled spaces.
            let mut row: Line = vec![Span::raw(" ")];
            if index == 0 {
                row.push(Span::styled(crate::glyphs::BRANCH.to_string(), dim));
            } else {
                row.push(Span::raw("   "));
            }
            for span in line {
                row.push(Span::styled(span.content, body));
            }
            truncate_line(&row, safe_width, "")
        })
        .collect()
}

/// Plain-text truncate (`truncateToWidth` over unstyled text) with an
/// explicit ellipsis.
pub(crate) fn truncate_text(text: &str, width: usize, ellipsis: &str) -> String {
    let line: Line = vec![Span::raw(text.to_string())];
    let truncated = truncate_line(&line, width, ellipsis);
    truncated
        .iter()
        .map(|s| s.content.as_str())
        .collect::<String>()
}

/// One shell-completion row (TS `ShellCompletionComponent`, standalone
/// form): the header mark, then the raw content under the branch gutter
/// when expanded (TS #2779 `guttered(width, Text(raw, 0, 0))`). A nonzero
/// exit is a failure unless a stopper ended the command: then the row
/// names who stopped it.
pub(crate) fn render_shell_completion(
    row: &ShellCompletionRow,
    detail: Detail,
    theme: &Theme,
    width: usize,
    leading: bool,
) -> Vec<Line> {
    let (failed, label) = match (row.exit_code, row.stopped_by) {
        (Some(0) | None, _) => (false, "Background shell command finished".to_string()),
        (Some(code), Some(stopper)) => (
            false,
            format!(
                "Background shell command stopped by {} - {}",
                stopper_name(stopper),
                exit_name(code)
            ),
        ),
        (Some(code), None) => (
            true,
            format!("Background shell command failed - exit {code}"),
        ),
    };
    let color = if failed {
        theme.fg_style(ThemeColor::Error)
    } else {
        theme.fg_style(ThemeColor::Muted)
    };
    let mark = if failed {
        crate::glyphs::FAIL
    } else {
        crate::glyphs::OK
    };
    let header = truncate_line(
        &vec![Span::styled(format!(" {mark} {label}"), color)],
        width,
        "",
    );
    let mut out = Vec::new();
    if leading {
        out.push(spacer());
    }
    out.push(header);
    if detail.tool_output_expanded() {
        out.extend(crate::branch::branch_block(
            &vec![Span::raw(row.content.clone())],
            theme,
            width,
        ));
    }
    out
}

/// Who stopped a background command, as the row's prose.
fn stopper_name(stopper: BashStopper) -> &'static str {
    match stopper {
        BashStopper::Agent => "the agent",
        BashStopper::User => "the user",
        BashStopper::Interrupt => "an interrupt",
    }
}

/// A stopped command's exit: the signal name for the stop signals
/// (`kill()` sends TERM, then KILL past its grace), the exit code
/// otherwise.
fn exit_name(code: i64) -> String {
    match code {
        -2 => "SIGINT".to_string(),
        -9 => "SIGKILL".to_string(),
        -15 => "SIGTERM".to_string(),
        other => format!("exit {other}"),
    }
}

/// Pad a rendered line to the full width with a base style (TS
/// `theme.bg` over `padToWidth`).
pub(crate) fn pad_with(mut line: Line, width: usize, base: Style) -> Line {
    let used: usize = line.iter().map(|s| str_width(&s.content)).sum();
    if used < width {
        line.push(Span::styled(" ".repeat(width - used), base));
    }
    line
}

/// One generic custom row (TS `CustomMessageComponent`, after #2779's one
/// shared layout): a leading blank, the bold `[<customType>]` label in
/// `customMessageLabel`, then the always-shown markdown body in
/// `customMessageText` under the branch gutter.
pub(crate) fn render_custom_panel(row: &CustomPanelRow, theme: &Theme, width: usize) -> Vec<Line> {
    let md = markdown_style(ThemeColor::CustomMessageText, theme);
    let mut out = vec![spacer()];
    out.extend(text_rows(
        &vec![custom_message_label(&row.custom_type, theme)],
        width,
    ));
    out.extend(crate::branch::branch_markdown(
        &row.content,
        &md,
        theme,
        width,
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::Detail;
    use crate::theme::{ColorMode, Theme};
    use crate::Span;

    fn theme() -> Theme {
        Theme::builtin("forge", ColorMode::TrueColor)
    }

    fn flat(row: &Line) -> String {
        row.iter().map(|s| s.content.as_str()).collect()
    }

    #[test]
    fn agent_message_header_shape() {
        let row = AgentMessageRow {
            direction: AgentMessageDirection::Received,
            counterpart: "model-probe".to_string(),
            message: "ready".to_string(),
            forward: None,
        };
        let rows = render_agent_message(&row, Detail::Overview, &theme(), 60, true);
        // Leading blank + the envelope summary line, no body preview.
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(rows[0].len(), 0);
        let header = flat(&rows[1]);
        assert_eq!(header.trim_end(), " & Agent message - v model-probe");
        // The collapsed row never carries the body text.
        assert!(!header.contains("ready"), "no preview: {header:?}");
        // Colors: green envelope (the operator's 2026-09-24 directive),
        // muted label, dim viewer-relative arrow plus name, and the
        // separator.
        let green = theme().fg_style(ThemeColor::Success);
        let muted = theme().fg_style(ThemeColor::Muted);
        let dim = theme().fg_style(ThemeColor::Dim);
        assert_eq!(rows[1][0], Span::styled(" ".to_string(), Style::default()));
        assert_eq!(rows[1][1], Span::styled("&".to_string(), green));
        assert_eq!(rows[1][3], Span::styled("Agent message".to_string(), muted));
        assert_eq!(rows[1][4], Span::styled(" - ".to_string(), dim));
        assert_eq!(rows[1][5], Span::styled("v model-probe".to_string(), dim));
    }

    #[test]
    fn agent_message_header_never_carries_the_body() {
        // An empty body and a long body render the SAME collapsed header:
        // no preview, no ellipsis (the operator's 2026-09-25 directive).
        for message in ["  \n  ".to_string(), format!("{} end", "word ".repeat(20))] {
            let row = AgentMessageRow {
                direction: AgentMessageDirection::Received,
                counterpart: "root".to_string(),
                message,
                forward: None,
            };
            let rows = render_agent_message(&row, Detail::Overview, &theme(), 60, false);
            assert_eq!(rows.len(), 1, "one header row: {rows:?}");
            let header = flat(&rows[0]).trim_end().to_string();
            assert_eq!(header, " & Agent message - v root");
            assert!(!header.contains("word"), "no preview: {header:?}");
            assert!(!header.contains("..."), "no ellipsis: {header:?}");
        }
    }

    /// The arrow is viewer-relative (the operator's 2026-09-25 directive):
    /// `up` on sent and queued rows (this chat's outgoing mail), `down` on
    /// received ones (incoming). The arrow comes from the row's actual
    /// direction and the collapsed row carries the shared `Agent message`
    /// label plus the arrow and counterpart name only.
    #[test]
    fn agent_message_arrows_follow_the_row_direction() {
        for (direction, arrow) in [
            (AgentMessageDirection::Received, "v"),
            (AgentMessageDirection::Sent, "^"),
            (AgentMessageDirection::Queued, "^"),
        ] {
            let row = AgentMessageRow {
                direction,
                counterpart: "worker".to_string(),
                message: "ping".to_string(),
                forward: None,
            };
            let rows = render_agent_message(&row, Detail::Overview, &theme(), 80, false);
            let header = flat(&rows[0]);
            assert!(
                header.contains(&format!("& Agent message - {arrow} worker")),
                "{direction:?} header: {header}"
            );
            assert!(
                !header.contains("ping"),
                "the body never leaks into the collapsed row: {header}"
            );
        }
    }

    #[test]
    fn agent_message_body_gutter_when_expanded() {
        let row = AgentMessageRow {
            direction: AgentMessageDirection::Received,
            counterpart: "root".to_string(),
            message: "line one\nline two".to_string(),
            forward: None,
        };
        let rows = render_agent_message(&row, Detail::All, &theme(), 60, false);
        // No leading blank (spacing decided otherwise), header, two body rows.
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert_eq!(flat(&rows[1]), " `- line one");
        assert_eq!(flat(&rows[2]), "    line two");
        let dim = theme().fg_style(ThemeColor::Dim);
        let body = theme().fg_style(ThemeColor::CustomMessageText);
        // The first rendered line carries the dim gutter, continuation rows
        // three unstyled spaces, both bodies in `customMessageText`.
        assert_eq!(rows[1][1], Span::styled("`- ".to_string(), dim));
        assert_eq!(rows[2][1], Span::raw("   "));
        assert!(rows[1]
            .iter()
            .any(|span| span.content == "line one" && span.style == body));
    }

    #[test]
    fn shell_completion_rows() {
        let ok = ShellCompletionRow {
            pid: Some(4371),
            exit_code: Some(0),
            stopped_by: None,
            content: "[bash-done pid:4371 exit:0]".to_string(),
        };
        let rows = render_shell_completion(&ok, Detail::Overview, &theme(), 60, true);
        assert_eq!(rows[0].len(), 0);
        assert_eq!(flat(&rows[1]), " ok Background shell command finished");
        assert_eq!(
            rows[1][0].style,
            theme().fg_style(ThemeColor::Muted),
            "muted when exit 0"
        );
        let failed = ShellCompletionRow {
            pid: Some(11),
            exit_code: Some(2),
            stopped_by: None,
            content: "[bash-done pid:11 exit:2]".to_string(),
        };
        let rows = render_shell_completion(&failed, Detail::Overview, &theme(), 60, false);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            flat(&rows[0]),
            " x Background shell command failed - exit 2"
        );
        assert_eq!(
            rows[0][0].style,
            theme().fg_style(ThemeColor::Error),
            "error when failed"
        );
        // The agent's own `srv.kill()`: the SIGTERM exit is its stop, a
        // muted row naming who stopped it, never a failure.
        let stopped = ShellCompletionRow {
            pid: Some(12),
            exit_code: Some(-15),
            stopped_by: Some(BashStopper::Agent),
            content: "[bash-done pid:12 exit:-15 stopped-by:agent]".to_string(),
        };
        let rows = render_shell_completion(&stopped, Detail::Overview, &theme(), 80, false);
        assert_eq!(
            rows,
            vec![vec![Span::styled(
                " ok Background shell command stopped by the agent - SIGTERM".to_string(),
                theme().fg_style(ThemeColor::Muted),
            )]]
        );
        // The expanded body is the raw content under the branch gutter
        // (TS #2193's expectation, the same layout #2779 mandates): the
        // gutter on the first content row, the four-column continuation
        // on the blank source line.
        let row = ShellCompletionRow {
            pid: Some(99),
            exit_code: Some(0),
            stopped_by: None,
            content: "[bash-done pid:99 exit:0]\n\nCommand: \"printf done\"".to_string(),
        };
        let rows = render_shell_completion(&row, Detail::All, &theme(), 60, true);
        let trimmed: Vec<String> = rows
            .iter()
            .map(|row| flat(row).trim_end().to_string())
            .collect();
        assert_eq!(
            trimmed,
            vec![
                "",
                " ok Background shell command finished",
                " `- [bash-done pid:99 exit:0]",
                "",
                "    Command: \"printf done\"",
            ],
            "{rows:?}"
        );
    }

    /// The un-boxed panel's label is the shared `customMessageLabel`
    /// span with no box background; the body carries `customMessageText`.
    #[test]
    fn custom_panel_guttered_shape() {
        let row = CustomPanelRow {
            custom_type: "autonomous_status".to_string(),
            content: "[autonomous-status: on]".to_string(),
        };
        let rows = render_custom_panel(&row, &theme(), 40);
        // The label is the shared `customMessageLabel` span, whole (bold
        // on the label fg) -- no box background anywhere on the row.
        assert_eq!(
            rows[1][1],
            custom_message_label("autonomous_status", &theme())
        );
        assert!(rows[1].iter().all(|span| span.style.bg.is_none()));
        // The body span carries the `customMessageText` foreground.
        let body = rows[2]
            .iter()
            .find(|span| span.content.contains("[autonomous-status: on]"))
            .expect("the body text renders");
        assert_eq!(
            body.style.fg,
            theme().fg_style(ThemeColor::CustomMessageText).fg
        );
    }
}
