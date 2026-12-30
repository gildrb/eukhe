use serde_json::Value;

use crate::input::keybindings::KeybindingsManager;
use crate::panels::menu_panel::{
  action_row, fill_row, menu_list_layout, pane_footer, pane_header_lines, plain_cell,
  scrub_controls, status_dot,
};
use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::width::{str_width, truncate_line, wrap_text};
use crate::{Line, Span};

mod render;

#[cfg(test)]
use render::format_duration;
use render::{marker_line, metadata_row, Columns};

const PREFERRED_VISIBLE: usize = 8;

const LIST_FRAME_ROWS: usize = 7;

pub const FIRST_TAIL_LINES: u32 = 50;

pub const TAIL_LINES: u32 = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BashActivity {
  pub id: String,
  pub command: String,
  pub pid: Option<u32>,
  pub started_at: Option<String>,
  pub status: BashStatus,
  pub exit_code: Option<i64>,
  pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BashStatus {
  Running,
  Other(String),
}

impl BashStatus {
  #[must_use]
  pub fn parse(status: String) -> Self {
    if let "running" = status.as_str() {
      Self::Running
    } else {
      Self::Other(status)
    }
  }

  #[must_use]
  pub fn as_str(&self) -> &str {
    match self {
      Self::Running => "running",
      Self::Other(status) => status,
    }
  }
}

impl std::fmt::Display for BashStatus {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(self.as_str())
  }
}

impl BashActivity {
  pub(crate) fn running(&self) -> bool {
    self.status == BashStatus::Running
  }
}

#[must_use]
pub fn parse_bash_activities(data: &Value) -> Vec<BashActivity> {
  let rows = data.get("activities").unwrap_or(data);
  let mut activities: Vec<BashActivity> = rows
    .as_array()
    .into_iter()
    .flatten()
    .filter_map(|row| {
      let id = row.get("id")?.as_str()?.trim();
      if id.is_empty() {
        return None;
      }
      Some(BashActivity {
        id: id.to_string(),
        command: row
          .get("command")
          .and_then(Value::as_str)
          .map_or_default(scrub_controls),
        pid: row
          .get("pid")
          .and_then(Value::as_u64)
          .and_then(|pid| pid.try_into().ok()),
        started_at: row
          .get("startedAt")
          .and_then(Value::as_str)
          .map(scrub_controls),
        status: BashStatus::parse(scrub_controls(
          row
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("unknown"),
        )),
        exit_code: row.get("exitCode").and_then(Value::as_i64),
        duration_ms: row.get("durationMs").and_then(Value::as_u64),
      })
    })
    .collect();
  activities.sort_by_key(|activity| !activity.running());
  activities
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Mode {
  List,
  Detail,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BashViewAction {
  Close,
  OpenDetail {
    id: String,
    generation: u64,
  },
  LoadMore {
    id: String,
    generation: u64,
    lines: u32,
  },
  Kill {
    id: String,
  },
  None,
}

#[derive(Debug)]
pub struct BashView {
  activities: Vec<BashActivity>,
  detail_generation: u64,
  selected: usize,
  mode: Mode,
  output_tail: Option<Vec<String>>,
  tail_window: u32,
  tail_complete: bool,
  loading_more: bool,
  open_retry: bool,
  scroll_from_end: usize,
  detail_region_rows: std::cell::Cell<usize>,
  error: Option<String>,
  fetch_error: bool,
  viewport_rows: usize,
}

impl BashView {
  #[must_use]
  pub fn new(activities: Vec<BashActivity>, viewport_rows: usize) -> Self {
    Self {
      activities,
      detail_generation: 0,
      selected: 0,
      mode: Mode::List,
      output_tail: None,
      tail_window: FIRST_TAIL_LINES,
      tail_complete: false,
      loading_more: false,
      open_retry: false,
      scroll_from_end: 0,
      detail_region_rows: std::cell::Cell::new(0),
      error: None,
      fetch_error: false,
      viewport_rows,
    }
  }

  fn reset_detail_output(&mut self) {
    self.output_tail = None;
    self.tail_window = FIRST_TAIL_LINES;
    self.tail_complete = false;
    self.loading_more = false;
    self.open_retry = false;
    self.scroll_from_end = 0;
  }

  pub fn apply_activities(&mut self, activities: Vec<BashActivity>) {
    let selected = self
      .activities
      .get(self.selected)
      .and_then(|current| activities.iter().position(|row| row.id == current.id));
    self.activities = activities;
    self.selected = selected.unwrap_or_default();
    if selected.is_none() {
      self.mode = Mode::List;
      self.reset_detail_output();
    }
  }

  pub fn set_output(&mut self, id: &str, tail: &str, generation: u64) {
    if self.mode != Mode::Detail
      || self.activities[self.selected].id != id
      || self.detail_generation != generation
    {
      return;
    }
    let lines: Vec<String> = tail.lines().map(scrub_controls).collect();
    self.open_retry = false;
    if self.fetch_error {
      self.clear_error();
    }
    if self.loading_more {
      self.loading_more = false;
      if let Some(output) = self
        .output_tail
        .as_mut()
        .filter(|output| lines.len() > output.len())
      {
        self.scroll_from_end = output.len();
        *output = lines;
      }
    } else {
      self.scroll_from_end = 0;
      self.output_tail = Some(lines);
    }
    let loaded = self.output_tail.as_ref().map_or(0, Vec::len);
    self.tail_complete = loaded < self.tail_window as usize || self.tail_window >= TAIL_LINES;
  }

  pub(crate) fn detail_id(&self) -> Option<String> {
    (self.mode == Mode::Detail).then(|| self.activities[self.selected].id.clone())
  }

  pub fn set_error(&mut self, error: String, fetch: bool, generation: Option<u64>) {
    if fetch {
      if generation.is_some_and(|generation| generation != self.detail_generation) {
        return;
      }
      if self.loading_more {
        self.tail_window = self
          .output_tail
          .as_ref()
          .map_or(FIRST_TAIL_LINES, |output| output.len() as u32);
      }
      self.loading_more = false;
      self.open_retry = false;
    }
    self.error = Some(error);
    self.fetch_error = fetch;
  }

  pub fn clear_error(&mut self) {
    self.error = None;
    self.fetch_error = false;
  }

  pub fn handle_key(&mut self, key: &str, kb: &KeybindingsManager) -> BashViewAction {
    if key == "ctrl+c" {
      return BashViewAction::Close;
    }
    let matches = kb.matcher(key);
    if matches("tui.select.cancel") {
      return BashViewAction::Close;
    }
    if matches("app.modal.back") {
      if self.mode == Mode::List {
        return BashViewAction::Close;
      }
      self.mode = Mode::List;
      self.error = None;
      self.reset_detail_output();
      return BashViewAction::None;
    }
    if matches("tui.select.up") {
      return self.move_selection(-1);
    }
    if matches("tui.select.down") {
      return self.move_selection(1);
    }
    if matches("tui.select.confirm") {
      return self.confirm_selection();
    }
    BashViewAction::None
  }

  fn move_selection(&mut self, delta: isize) -> BashViewAction {
    if self.mode == Mode::Detail {
      return self.scroll_output(delta);
    }
    if !self.activities.is_empty() {
      let next = self
        .selected
        .saturating_add_signed(delta)
        .min(self.activities.len() - 1);
      self.selected = self.activities[..next]
        .iter()
        .position(|row| row.id == self.activities[next].id)
        .unwrap_or(next);
    }
    BashViewAction::None
  }

  fn scroll_output(&mut self, delta: isize) -> BashViewAction {
    let Some(output) = self.output_tail.as_ref().map(Vec::len) else {
      if self.fetch_error && !self.open_retry {
        self.open_retry = true;
        return BashViewAction::OpenDetail {
          id: self.activities[self.selected].id.clone(),
          generation: self.detail_generation,
        };
      }
      return BashViewAction::None;
    };
    let height = self.detail_region_rows.get();
    if height == 0 {
      return BashViewAction::None;
    }
    let top = output.saturating_sub(height);
    let from_end = self.scroll_from_end.min(top);
    if delta < 0 {
      if from_end < top {
        self.scroll_from_end = from_end + 1;
        return BashViewAction::None;
      }
      if !self.tail_complete && !self.loading_more {
        let next = self.tail_window.saturating_mul(2).min(TAIL_LINES);
        if next > self.tail_window {
          self.tail_window = next;
          self.loading_more = true;
          return BashViewAction::LoadMore {
            id: self.activities[self.selected].id.clone(),
            generation: self.detail_generation,
            lines: next,
          };
        }
        self.tail_complete = true;
      }
      BashViewAction::None
    } else {
      self.scroll_from_end = from_end.saturating_sub(1);
      BashViewAction::None
    }
  }

  fn confirm_selection(&mut self) -> BashViewAction {
    let Some(activity) = self.activities.get(self.selected) else {
      return BashViewAction::None;
    };
    if self.mode == Mode::Detail {
      return if activity.running() {
        BashViewAction::Kill {
          id: activity.id.clone(),
        }
      } else {
        BashViewAction::None
      };
    }
    let id = activity.id.clone();
    self.mode = Mode::Detail;
    self.detail_generation = self.detail_generation.wrapping_add(1);
    self.reset_detail_output();
    BashViewAction::OpenDetail {
      id,
      generation: self.detail_generation,
    }
  }

  fn visible_items(&self) -> usize {
    let reserved = LIST_FRAME_ROWS + self.error_rows();
    if self.viewport_rows <= reserved {
      return 0;
    }
    menu_list_layout(
      Some(self.viewport_rows),
      PREFERRED_VISIBLE,
      self.activities.len(),
      reserved,
      1,
    )
  }

  fn error_rows(&self) -> usize {
    if self.error.is_some() {
      2
    } else {
      0
    }
  }

  pub fn render(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
    match &self.mode {
      Mode::List => self.render_list(theme, width, kb),
      Mode::Detail => self.render_detail(theme, width, kb),
    }
  }

  fn render_list(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
    let running = self
      .activities
      .iter()
      .filter(|activity| activity.running())
      .count();
    let counts = vec![(ThemeColor::Success, format!("{running} running"))];
    let mut lines = pane_header_lines(theme, width, "Bash", &counts, None);
    if self.activities.is_empty() {
      lines.push(vec![
        Span::raw("  "),
        theme.fg_span(ThemeColor::Muted, "No background commands"),
      ]);
    } else {
      let columns = Columns::new(width, &self.activities);
      lines.push(columns.header_row(theme, width));
      let selected = self.selected;
      let visible = self.visible_items();
      let start = selected
        .saturating_sub(visible / 2)
        .min(self.activities.len().saturating_sub(visible));
      let end = (start + visible).min(self.activities.len());
      for (index, activity) in self.activities[start..end].iter().enumerate() {
        let is_selected = start + index == selected;
        lines.push(columns.activity_row(theme, width, activity, is_selected));
      }
      if visible > 0 && (start > 0 || end < self.activities.len()) {
        lines.push(vec![
          Span::raw("  "),
          theme.fg_span(
            ThemeColor::Muted,
            format!("({}/{})", selected + 1, self.activities.len()),
          ),
        ]);
      }
    }
    lines = pane_footer(
      lines,
      theme,
      width,
      self.error.as_deref(),
      &Self::list_hint(kb),
    );
    lines.truncate(self.viewport_rows.max(1));
    lines
  }

  fn render_detail(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
    let activity = &self.activities[self.selected];
    let command_exact = scrub_controls(&activity.command);
    let (actions, run_hint) = if activity.running() {
      let cancel = action_row(
        theme,
        width,
        "Cancel command",
        "Terminate the running process",
        true,
      );
      let confirm = kb.key_label_or("tui.select.confirm", "Enter");
      (Some([Vec::new(), cancel]), format!(" - {confirm} run"))
    } else {
      (None, String::new())
    };
    let fixed = 6 + actions.as_ref().map_or(0, |rows| rows.len()) + self.error_rows();
    let budget = self.viewport_rows.saturating_sub(fixed);
    let command_width = width.saturating_sub(4).max(10);
    let command_wrapped = wrap_text(&command_exact, command_width);
    let command_rows = command_wrapped.len().min(budget.saturating_sub(1));
    let command_clipped = command_wrapped.len() > command_rows;
    let output_rows = budget.saturating_sub(command_rows);
    let mut lines = Vec::new();
    lines.push(vec![theme.fg_span(
      ThemeColor::BorderMuted,
      crate::render::glyphs::RULE.repeat(width.max(1)),
    )]);
    lines.push(metadata_row(theme, width, activity));
    if command_rows > 0 {
      let shown = command_rows - usize::from(command_clipped);
      for line in command_wrapped.into_iter().take(shown) {
        let mut row = vec![Span::raw("  ")];
        row.extend(line);
        lines.push(truncate_line(&row, width, ""));
      }
      if command_clipped {
        lines.push(vec![
          Span::raw("  "),
          theme.fg_span(ThemeColor::Dim, crate::render::glyphs::ELLIPSIS.to_string()),
        ]);
      }
    }
    lines.push(Vec::new());
    if output_rows > 0 {
      let region_end = lines.len() + output_rows;
      let note = |text: &'static str| vec![Span::raw("  "), theme.fg_span(ThemeColor::Dim, text)];
      match self.output_tail.as_deref() {
        None => lines.push(note("Fetching output...")),
        Some([]) => lines.push(note("No output yet")),
        Some(output) => {
          let len = output.len();
          let from_end = self.scroll_from_end.min(len.saturating_sub(output_rows));
          let window_start = len.saturating_sub(output_rows + from_end);
          let more_bottom = from_end > 0 && output_rows > 1;
          let more_top =
            (window_start > 0 || !self.tail_complete) && output_rows - usize::from(more_bottom) > 1;
          let content = output_rows - usize::from(more_top) - usize::from(more_bottom);
          let start = window_start + usize::from(more_top);
          let shown = content.min(len - start);
          if more_top {
            lines.push(marker_line(theme, width, crate::render::glyphs::ELLIPSIS));
          }
          for line in &output[start..start + shown] {
            lines.push(truncate_line(
              &vec![
                Span::raw("  "),
                theme.fg_span(ThemeColor::Muted, line.clone()),
              ],
              width,
              "",
            ));
          }
          if more_bottom {
            lines.push(marker_line(theme, width, crate::render::glyphs::DOWN));
          }
        }
      }
      lines.resize_with(region_end, Vec::new);
    }
    lines.extend(actions.into_iter().flatten());
    lines = pane_footer(
      lines,
      theme,
      width,
      self.error.as_deref(),
      &Self::detail_hint(kb, &run_hint),
    );
    lines.truncate(self.viewport_rows.max(1));
    self.detail_region_rows.set(output_rows);
    lines
  }
  fn list_hint(kb: &KeybindingsManager) -> String {
    let cancel = kb.key_label_or("tui.select.cancel", "Esc");
    let back = kb
      .first_label("app.modal.back")
      .map_or_default(|back| format!("{back}/"));
    format!(
      "{} move - {} open - {back}{cancel} close",
      movement_keys(kb),
      kb.key_label_or("tui.select.confirm", "Enter"),
    )
  }

  fn detail_hint(kb: &KeybindingsManager, run_hint: &str) -> String {
    format!(
      "{} scroll{run_hint} - {} back - {} close",
      movement_keys(kb),
      kb.key_label_or("app.modal.back", crate::render::glyphs::KEY_LEFT),
      kb.key_label_or("tui.select.cancel", "Esc"),
    )
  }
}

fn movement_keys(kb: &KeybindingsManager) -> String {
  format!(
    "{}/{}",
    kb.key_label_or("tui.select.up", crate::render::glyphs::KEY_UP),
    kb.key_label_or("tui.select.down", crate::render::glyphs::KEY_DOWN),
  )
}

#[cfg(test)]
mod tests;
