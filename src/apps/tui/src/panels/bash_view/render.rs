use super::{
  fill_row, plain_cell, scrub_controls, status_dot, str_width, truncate_line, BashActivity, Line,
  Span, Theme, ThemeColor,
};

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
    let status = activities
      .iter()
      .map(|activity| str_width(activity.status.as_str()) + 2)
      .chain([str_width("Status")])
      .max()
      .unwrap_or(0);
    let fixed = 2 + 2 + 2 + 2 + duration_content + pid + status;
    let command = width.saturating_sub(fixed);
    Self {
      command,
      duration: duration_content,
      pid,
      status,
    }
  }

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
      (
        crate::render::glyphs::POINTER,
        theme.bold(Span::raw(command)),
      )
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
    fill_row(&row, selected, width, theme.selection_row_style())
  }
}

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

pub(super) fn metadata_row(theme: &Theme, width: usize, activity: &BashActivity) -> Line {
  let mut row = vec![Span::raw("  ")];
  let mut fact = |label: &'static str, value: String| {
    row.push(theme.fg_span(ThemeColor::Dim, label));
    row.push(theme.fg_span(ThemeColor::Muted, value));
    row.push(theme.fg_span(ThemeColor::Dim, crate::render::glyphs::SEP));
  };
  if let Some(pid) = activity.pid {
    fact("pid ", pid.to_string());
  }
  if let Some(started) = activity.started_at.as_deref() {
    fact(
      "started ",
      crate::panels::heartbeats_picker::format_timestamp(started),
    );
  }
  if let Some(ms) = activity.duration_ms {
    fact("duration ", format_duration(Some(ms)));
  }
  let (dot, _) = status_dot(activity.status.as_str());
  let (color, exit_code) = status_state(activity);
  let status = exit_code.map_or_else(
    || format!("{dot} {}", activity.status),
    |code| format!("{dot} exit {code}"),
  );
  row.push(theme.fg_span(color, status));
  truncate_line(&row, width, "")
}

pub(super) fn marker_line(theme: &Theme, width: usize, marker: &str) -> Line {
  let line = vec![
    Span::raw("  "),
    theme.fg_span(ThemeColor::Dim, marker.to_string()),
  ];
  truncate_line(&line, width, "")
}

fn single_line(value: &str) -> String {
  value.split_whitespace().collect::<Vec<_>>().join(" ")
}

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
