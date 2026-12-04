//! The studio layout (`eukhe --rex`): the chat as an app's main screen.
//! A title bar on top, the transcript in a centered column, the user's
//! messages as right-aligned bubbles, tool rows as an indented work log,
//! and the composer as a filled panel with the status line in it. The
//! session state, the entries' own renderers and every picker are the
//! terminal layout's; this module only places their rows.
//!
//! Rex reads the run's state from OSC 7501 reports (`ProgramStatus`): a
//! working turn, a step waiting on approval, an unseen finished answer.

use crate::chrome::ChromeState;
use crate::style::{Modifier, Style};
use crate::theme::{Theme, ThemeBg, ThemeColor};
use crate::width::{line_width, str_width, truncate_line, truncate_to_width};
use crate::{Line, Span};

/// How the fullscreen chat lays its rows out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    /// The transcript and the dock across the whole width.
    #[default]
    Terminal,
    /// The app layout this module places.
    Studio,
}

/// The widest the transcript column grows; wider panes center it.
const COLUMN_MAX: usize = 100;
/// The widest a bubble grows, as a share of the column (percent).
const BUBBLE_SHARE: usize = 75;
/// The composer's placeholder while the editor is empty.
pub(crate) const PLACEHOLDER: &str = "Message eukhe, / for commands";

/// Where the column sits in a pane: `margin` blank columns, then `width`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Column {
    pub(crate) margin: usize,
    pub(crate) width: usize,
}

/// The column of a `width`-wide pane: at most [`COLUMN_MAX`], one blank
/// column at least on each side.
pub(crate) fn column(width: usize) -> Column {
    let inner = width.saturating_sub(2).clamp(1, COLUMN_MAX);
    Column {
        margin: width.saturating_sub(inner) / 2,
        width: inner,
    }
}

/// `rows` moved right by `margin` blank columns.
pub(crate) fn shift(rows: Vec<Line>, margin: usize) -> Vec<Line> {
    rows.into_iter()
        .map(|row| {
            let mut shifted = vec![Span::raw(" ".repeat(margin))];
            shifted.extend(row);
            shifted
        })
        .collect()
}

/// `row` on the `fill` background, padded to `width`: spans without a
/// background of their own take it.
fn on_surface(row: &Line, fill: Style, width: usize) -> Line {
    let row = truncate_line(row, width, "");
    let used = line_width(&row);
    let mut out: Line = row
        .into_iter()
        .map(|span| {
            if span.style.bg.is_none() {
                Span::styled(span.content, span.style.patch(fill))
            } else {
                span
            }
        })
        .collect();
    out.push(Span::styled(" ".repeat(width.saturating_sub(used)), fill));
    out
}

/// The title bar: the session's name (or `New chat`) on the left, the
/// product on the right, on the panel background across the pane.
pub(crate) fn title_bar(chrome: &ChromeState, theme: &Theme, width: usize) -> Line {
    let fill = theme.bg_style(ThemeBg::ToolPanelBg);
    let title_style = theme
        .fg_style(ThemeColor::Text)
        .add_modifier(Modifier::BOLD);
    let brand = "eukhe ";
    let room = width.saturating_sub(str_width(brand) + 2);
    let title = truncate_to_width(
        chrome.session_name.as_deref().unwrap_or("New chat"),
        room,
        crate::glyphs::ELLIPSIS,
    );
    let gap = width.saturating_sub(1 + str_width(&title) + str_width(brand));
    on_surface(
        &vec![
            Span::raw(" "),
            Span::styled(title, title_style),
            Span::raw(" ".repeat(gap)),
            Span::styled(brand.to_string(), theme.fg_style(ThemeColor::Dim)),
        ],
        fill,
        width,
    )
}

/// A user message as a bubble on the user-message background, as wide as
/// its text (at most [`BUBBLE_SHARE`] of the column) and flush right,
/// with one padding row above and below.
pub(crate) fn user_bubble(
    text: &str,
    theme: &Theme,
    code_block_indent: &str,
    width: usize,
) -> Vec<Line> {
    let widest = (width * BUBBLE_SHARE / 100).max(12).min(width);
    // The user block pads two columns on the left; two more on the right.
    let natural = text.lines().map(str_width).max().unwrap_or(0) + 4;
    let bubble = natural.min(widest);
    let fill = theme.bg_style(ThemeBg::UserMessageBg);
    let pad = vec![Span::styled(" ".repeat(bubble), fill)];
    let mut rows = vec![pad.clone()];
    rows.extend(crate::chat::render_user_block(
        text,
        theme,
        code_block_indent,
        bubble,
    ));
    rows.push(pad);
    shift(rows, width - bubble)
}

/// Tool rows as the turn's work log: each row behind a dim bar gutter;
/// blank rows stay blank.
pub(crate) fn work_log(rows: Vec<Line>, theme: &Theme) -> Vec<Line> {
    let gutter = theme.fg_style(ThemeColor::BorderMuted);
    rows.into_iter()
        .map(|row| {
            if row.is_empty() {
                return row;
            }
            let mut out = vec![Span::styled(format!(" {} ", crate::glyphs::BAR), gutter)];
            out.extend(row);
            out
        })
        .collect()
}

/// The columns [`work_log`] puts before a row.
pub(crate) const WORK_LOG_INDENT: usize = 3;

/// The composer panel: the editor rows (`editor`, the caret at `cursor`
/// within them) and the status line, on the panel background with one
/// column of padding on each side and a blank row above, between and
/// below. Answers the rows and the caret within them.
pub(crate) fn composer(
    editor: Vec<Line>,
    cursor: Option<(usize, usize)>,
    status: Line,
    theme: &Theme,
    width: usize,
) -> (Vec<Line>, Option<(usize, usize)>) {
    let fill = theme.bg_style(ThemeBg::ToolPanelBg);
    let inner = width.saturating_sub(2);
    let blank = || vec![Span::styled(" ".repeat(width), fill)];
    let padded = |row: Line| {
        let mut out = vec![Span::styled(" ".to_string(), fill)];
        out.extend(on_surface(&row, fill, inner));
        out.push(Span::styled(" ".to_string(), fill));
        out
    };
    let mut rows = vec![blank()];
    rows.extend(editor.into_iter().map(padded));
    rows.push(blank());
    rows.push(padded(status));
    rows.push(blank());
    (rows, cursor.map(|(row, col)| (row + 1, col + 1)))
}

/// The editor's width inside [`composer`].
pub(crate) fn composer_inner(width: usize) -> usize {
    width.saturating_sub(2)
}

/// What a run reports to the terminal (OSC 7501's `state`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramStatus {
    /// Waiting for the next message.
    Idle,
    /// A turn runs.
    Working,
    /// A step waits for the user's approval.
    Blocked,
    /// A turn finished since the last message.
    Done,
}

impl ProgramStatus {
    /// The status after `self` when the view now shows `now` (a
    /// [`ProgramStatus::Done`] stays until work starts again).
    #[must_use]
    pub fn next(self, now: ProgramStatus) -> ProgramStatus {
        match (self, now) {
            (
                ProgramStatus::Working | ProgramStatus::Blocked | ProgramStatus::Done,
                ProgramStatus::Idle,
            ) => ProgramStatus::Done,
            (_, now) => now,
        }
    }

    /// The OSC 7501 report of this status, with the session's `title`.
    #[must_use]
    pub fn report(self, title: Option<&str>) -> String {
        use base64::Engine as _;
        let state = match self {
            ProgramStatus::Idle => "idle",
            ProgramStatus::Working => "working",
            ProgramStatus::Blocked => "blocked:kind=permission",
            ProgramStatus::Done => "done",
        };
        let title = title
            .map(|title| {
                let clean: String = title.chars().filter(|c| !c.is_control()).collect();
                format!(
                    ":title={}",
                    base64::engine::general_purpose::STANDARD.encode(clean)
                )
            })
            .unwrap_or_default();
        format!("\x1b]7501;state={state}:app=eukhe{title}\x1b\\")
    }
}
