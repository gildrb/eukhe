use super::{
  default_heartbeat_name, fill_row, human_schedule, next_run_label, plain_cell, session_label,
  single_line, source_label, status_dot, str_width, truncate_line, DeliveryMode, HeartbeatEntry,
  Line, Span, Theme, ThemeColor,
};

const INTERVAL_CAP: usize = 18;
const LABEL_CAP: usize = 32;
const NEXT_RUN_CELL: usize = 8;

fn delivery_label(entry: &HeartbeatEntry) -> &'static str {
  match entry.job.delivery_mode {
    Some(DeliveryMode::FollowUp) => "follow-up",
    Some(DeliveryMode::Steer) | None => "steer",
  }
}

pub(super) fn detail_pairs(
  entry: &HeartbeatEntry,
  schedule: String,
  now_ms: u64,
) -> Vec<(&'static str, String)> {
  let mut pairs = vec![
    ("created", source_label(entry).to_string()),
    ("session", session_label(entry)),
    ("delivery", delivery_label(entry).to_string()),
    ("schedule", human_schedule_pair(entry, schedule)),
    (
      "next run",
      next_run_label(entry.job.next_run_at.as_deref(), now_ms),
    ),
    ("runs", entry.job.run_count.to_string()),
  ];
  if let Some(error) = entry.job.last_error.as_deref() {
    let error = single_line(error);
    if !error.is_empty() {
      pairs.push(("last error", error));
    }
  }
  pairs
}

fn human_schedule_pair(entry: &HeartbeatEntry, human: String) -> String {
  let expression = entry.job.schedule_expression.trim();
  if human == expression {
    human
  } else {
    format!("{human} ({expression})")
  }
}

pub(super) fn detail_block_lines(
  theme: &Theme,
  width: usize,
  pairs: &[(&'static str, String)],
) -> Vec<Line> {
  let label_width = pairs
    .iter()
    .map(|(label, _)| label.chars().count())
    .max()
    .unwrap_or(0)
    .min(16);
  pairs
    .iter()
    .map(|(label, value)| {
      truncate_line(
        &vec![
          Span::raw("  "),
          theme.fg_span(ThemeColor::Dim, format!("{label:<label_width$}  ")),
          theme.fg_span(ThemeColor::Muted, value.clone()),
        ],
        width,
        "",
      )
    })
    .collect()
}

fn row_primary(entry: &HeartbeatEntry) -> String {
  entry
    .job
    .display_label()
    .map(str::to_string)
    .or_else(|| {
      let prompt = single_line(&entry.job.prompt);
      (!prompt.is_empty()).then_some(prompt)
    })
    .unwrap_or_else(|| default_heartbeat_name(entry).to_string())
}

pub(super) struct Columns {
  interval: usize,
  label: usize,
}

impl Columns {
  pub(super) fn new(width: usize, entries: &[HeartbeatEntry]) -> Self {
    let interval_content = entries
      .iter()
      .map(|entry| str_width(&human_schedule(&entry.job.schedule_expression)))
      .chain([str_width("Interval")])
      .max()
      .unwrap_or(0)
      .min(INTERVAL_CAP);
    let status = entries
      .iter()
      .map(|entry| str_width(entry.job.status.as_str()) + 2)
      .chain([str_width("Status")])
      .max()
      .unwrap_or(0);
    let label_content = entries
      .iter()
      .map(|entry| str_width(&row_primary(entry)))
      .chain([str_width("Label")])
      .max()
      .unwrap_or(0);
    let fixed = 2 + 2 + 2 + 2 + 2 + NEXT_RUN_CELL + status;
    let label = label_content
      .min(LABEL_CAP)
      .min(width.saturating_sub(fixed + interval_content));
    Self {
      interval: interval_content.min(width.saturating_sub(fixed + label)),
      label,
    }
  }

  pub(super) fn header_row(&self, theme: &Theme, width: usize) -> Line {
    let mut row = vec![Span::raw("  ")];
    row.push(theme.fg_span(ThemeColor::Dim, plain_cell("Interval", self.interval)));
    row.push(Span::raw("  "));
    row.push(theme.fg_span(ThemeColor::Dim, plain_cell("Label", self.label)));
    row.push(Span::raw("  "));
    row.push(theme.fg_span(ThemeColor::Dim, plain_cell("Next run", NEXT_RUN_CELL)));
    row.push(Span::raw("  "));
    row.push(theme.fg_span(ThemeColor::Dim, "Status".to_string()));
    truncate_line(&row, width, "")
  }

  pub(super) fn entry_row(
    &self,
    theme: &Theme,
    width: usize,
    entry: &HeartbeatEntry,
    selected: bool,
    now_ms: u64,
  ) -> Line {
    let status_color = if entry.job.is_active() {
      ThemeColor::Success
    } else {
      ThemeColor::Warning
    };
    let label = plain_cell(&row_primary(entry), self.label);
    let (marker, label) = if selected {
      (crate::render::glyphs::POINTER, theme.bold(Span::raw(label)))
    } else {
      (" ", theme.fg_span(ThemeColor::Text, label))
    };
    let mut row = vec![Span::raw(marker)];
    row.push(Span::raw(" "));
    row.push(theme.fg_span(
      ThemeColor::Muted,
      plain_cell(
        &human_schedule(&entry.job.schedule_expression),
        self.interval,
      ),
    ));
    row.push(Span::raw("  "));
    row.push(label);
    row.push(Span::raw("  "));
    row.push(theme.fg_span(
      ThemeColor::Muted,
      plain_cell(
        &next_run_label(entry.job.next_run_at.as_deref(), now_ms),
        NEXT_RUN_CELL,
      ),
    ));
    row.push(Span::raw("  "));
    let (dot, _) = status_dot(entry.job.status.as_str());
    row.push(theme.fg_span(status_color, format!("{dot} {}", entry.job.status)));
    fill_row(&row, selected, width, theme.selection_row_style())
  }
}
