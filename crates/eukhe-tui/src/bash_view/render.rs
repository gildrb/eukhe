//! Bash activity columns, metadata and duration labels.

use super::{
    fill_row, plain_cell, scrub_controls, status_dot, str_width, truncate_line, BashActivity, Line,
    Span, Theme, ThemeColor,
};

/// The table's column geometry: the command, duration, pid, and status
/// cells sized over the rows and their header labels, with the command
/// column taking whatever width remains.
pub(super) struct Columns {
    command: usize,
    duration: usize,
    pid: usize,
    status: usize,
}

impl Columns {
    pub(super) fn new(width: usize, activities: &[BashActivity]) -> Self {
        let duration_content = activities
            .iter()
            .map(|activity| str_width(&format_duration(activity.duration_ms)))
            .chain([str_width("Duration")])
            .max()
            .unwrap_or(0);
        let pid = activities
            .iter()
            .filter_map(|activity| activity.pid)
            .map(|pid| str_width(&pid.to_string()))
            .chain([str_width("PID")])
            .max()
            .unwrap_or(0);
        // The status cell carries the operator's status dot beside the
        // word (menu_panel::status_dot).
        let status = activities
            .iter()
            .map(|activity| str_width(activity.status.as_str()) + 2)
            .chain([str_width("Status")])
            .max()
            .unwrap_or(0);
        // The fixed cells: the indent, the three two-column gaps, and
        // the duration, pid, and status columns.
        let fixed = 2 + 2 + 2 + 2 + duration_content + pid + status;
        // The command column carries the full remaining width (the
        // operator's width-distribution ruling, 2026-09-25): the fixed
        // fact columns hug their content, the command prose column
        // absorbs the rest, so the columns together span the terminal --
        // no dead space past the last column.
        let command = width.saturating_sub(fixed);
        Self {
            command,
            duration: duration_content,
            pid,
            status,
        }
    }

    /// The dim column header row.
    pub(super) fn header_row(&self, theme: &Theme, width: usize) -> Line {
        let mut row = vec![Span::raw("  ")];
        row.push(theme.fg_span(ThemeColor::Dim, plain_cell("Command", self.command)));
        row.push(Span::raw("  "));
        row.push(theme.fg_span(ThemeColor::Dim, plain_cell("Duration", self.duration)));
        row.push(Span::raw("  "));
        row.push(theme.fg_span(ThemeColor::Dim, plain_cell("PID", self.pid)));
        row.push(Span::raw("  "));
        row.push(theme.fg_span(ThemeColor::Dim, plain_cell("Status", self.status)));
        truncate_line(&row, width, "")
    }

    /// One columned row: the command, the duration, the pid, and the
    /// status word in its status color (running green, a nonzero exit
    /// red -- failed -- everything else dim). The selected row's wash
    /// spans the full frame width (the operator's "table fills the
    /// width" ruling) while the columns keep their content-hug
    /// geometry.
    pub(super) fn activity_row(
        &self,
        theme: &Theme,
        width: usize,
        activity: &BashActivity,
        selected: bool,
    ) -> Line {
        let (status_color, _) = status_state(activity);
        let command = plain_cell(
            &single_line(&scrub_controls(&activity.command)),
            self.command,
        );
        let (pointer, command) = if selected {
            (crate::glyphs::POINTER, theme.bold(Span::raw(command)))
        } else {
            (" ", theme.fg_span(ThemeColor::Text, command))
        };
        let mut row = vec![Span::raw(pointer)];
        row.push(Span::raw(" "));
        row.push(command);
        row.push(Span::raw("  "));
        row.push(theme.fg_span(
            ThemeColor::Muted,
            plain_cell(&format_duration(activity.duration_ms), self.duration),
        ));
        row.push(Span::raw("  "));
        row.push(
            theme.fg_span(
                ThemeColor::Muted,
                plain_cell(
                    &activity
                        .pid
                        .map_or_else(|| "--".to_string(), |pid| pid.to_string()),
                    self.pid,
                ),
            ),
        );
        row.push(Span::raw("  "));
        let (dot, _) = status_dot(activity.status.as_str());
        row.push(theme.fg_span(
            status_color,
            plain_cell(&format!("{dot} {}", activity.status), self.status),
        ));
        // The selected row paints the ONE shared selection style (the
        // operator's 2026-09-28 consistency rule): the same one band
        // color the hover paints, the same band the dock's groups and
        // the agents view's rows carry.
        fill_row(&row, selected, width, theme.selection_row_style())
    }
}

/// The status state's color (the operator's color-coding directive, on
/// the existing status vocabulary): running green, a settled nonzero
/// exit red -- the failed state -- everything else dim.
fn status_state(activity: &BashActivity) -> (ThemeColor, Option<i64>) {
    if activity.running() {
        return (ThemeColor::Success, None);
    }
    let color = if activity.exit_code.is_some_and(|code| code != 0) {
        ThemeColor::Error
    } else {
        ThemeColor::Dim
    };
    (color, activity.exit_code)
}

/// The drill-in's one metadata row (the operator's refined shape): pid,
/// started, and duration joined by dim dots, with the status dot and
/// word trailing in its state color -- the facts that frame the command,
/// one row, not a block of labeled pairs.
pub(super) fn metadata_row(theme: &Theme, width: usize, activity: &BashActivity) -> Line {
    let mut row = vec![Span::raw("  ")];
    // Every optional fact has a successor: the status is always last.
    let mut fact = |label: &'static str, value: String| {
        row.push(theme.fg_span(ThemeColor::Dim, label));
        row.push(theme.fg_span(ThemeColor::Muted, value));
        row.push(theme.fg_span(ThemeColor::Dim, crate::glyphs::SEP));
    };
    if let Some(pid) = activity.pid {
        fact("pid ", pid.to_string());
    }
    if let Some(started) = activity.started_at.as_deref() {
        fact(
            "started ",
            crate::heartbeats_picker::format_timestamp(started),
        );
    }
    if let Some(ms) = activity.duration_ms {
        fact("duration ", format_duration(Some(ms)));
    }
    // The status rides last in its state color: the dot from the shared
    // status vocabulary and the current subtitle word (`running`, `exit
    // N`, or the wire's own status).
    let (dot, _) = status_dot(activity.status.as_str());
    let (color, exit_code) = status_state(activity);
    let status = exit_code.map_or_else(
        || format!("{dot} {}", activity.status),
        |code| format!("{dot} exit {code}"),
    );
    row.push(theme.fg_span(color, status));
    truncate_line(&row, width, "")
}

/// A dim region marker row (`...` over the region's first row while
/// output continues above it, `v` under the last while the window
/// sits lifted off the newest output).
pub(super) fn marker_line(theme: &Theme, width: usize, marker: &str) -> Line {
    let line = vec![
        Span::raw("  "),
        theme.fg_span(ThemeColor::Dim, marker.to_string()),
    ];
    truncate_line(&line, width, "")
}

/// `single_line`: collapse all whitespace runs to single spaces.
fn single_line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The duration cell: whole milliseconds read as a compact human word
/// (`780ms`, `3.4s`, `2m 05s`), `--` when the wire carries none.
pub(super) fn format_duration(duration_ms: Option<u64>) -> String {
    let Some(ms) = duration_ms else {
        return "--".to_string();
    };
    if ms < 1_000 {
        return format!("{ms}ms");
    }
    let total_seconds = ms / 1_000;
    if total_seconds < 60 {
        return format!("{total_seconds}.{}s", (ms % 1_000) / 100);
    }
    let minutes = total_seconds / 60;
    let seconds = total_seconds % 60;
    format!("{minutes}m {seconds:02}s")
}
