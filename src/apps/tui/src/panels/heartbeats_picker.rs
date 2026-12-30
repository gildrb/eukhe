use serde_json::Value;

use crate::input::keybindings::KeybindingsManager;
use crate::panels::config_selector::{list_window, selection_step};
use crate::panels::menu_panel::{
  action_row, fill_row, menu_list_layout, pane_footer, pane_header_lines, plain_cell, status_dot,
};
use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::width::{str_width, truncate_line, wrap_text};
use crate::{Line, Span};

mod data;

pub use data::{
  default_heartbeat_name, format_timestamp, next_run_label, parse_heartbeat_job, parse_heartbeats,
  scope_heartbeats, session_label, single_line, sort_heartbeats, source_label, DeliveryMode,
  HeartbeatEntry, HeartbeatJob, JobSource, JobStatus,
};

mod schedule;

pub use schedule::human_schedule;

mod render;

use render::{detail_block_lines, detail_pairs, Columns};

const PREFERRED_VISIBLE: usize = 8;

const LIST_FRAME_ROWS: usize = 7;

const MAX_DETAIL_ROWS: usize = 7;

const ACTION_COUNT: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeartbeatAction {
  Pause,
  Resume,
  Stop,
}

impl HeartbeatAction {
  #[must_use]
  pub fn as_wire(self) -> &'static str {
    match self {
      HeartbeatAction::Pause => "pause",
      HeartbeatAction::Resume => "resume",
      HeartbeatAction::Stop => "stop",
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Mode {
  List,
  Detail { action_index: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeartbeatsPickerAction {
  Close,
  Manage {
    active_session_id: String,
    job_id: String,
    action: HeartbeatAction,
  },
  None,
}

#[derive(Debug)]
pub struct HeartbeatsPicker {
  heartbeats: Vec<HeartbeatEntry>,
  selected_heartbeat_id: Option<String>,
  mode: Mode,
  fetch_error: Option<String>,
  error: Option<String>,
  viewport_rows: usize,
}

impl HeartbeatsPicker {
  #[must_use]
  pub fn new(
    heartbeats: Vec<HeartbeatEntry>,
    fetch_error: Option<String>,
    preselect: Option<String>,
    viewport_rows: usize,
  ) -> Self {
    let mut picker = HeartbeatsPicker {
      heartbeats,
      selected_heartbeat_id: preselect,
      mode: Mode::List,
      fetch_error,
      error: None,
      viewport_rows,
    };
    picker.conform_selection();
    picker
  }

  pub fn apply_catalog(&mut self, heartbeats: Vec<HeartbeatEntry>, fetch_error: Option<String>) {
    self.heartbeats = heartbeats;
    self.fetch_error = fetch_error;
    self.conform_selection();
  }

  pub fn apply_managed_job(&mut self, updated: HeartbeatJob, stopped: bool) {
    if stopped {
      self.heartbeats.retain(|entry| entry.job.id != updated.id);
    } else if let Some(entry) = self
      .heartbeats
      .iter_mut()
      .find(|entry| entry.job.id == updated.id)
    {
      entry.job = updated;
    }
    self.conform_selection();
    self.back_to_list();
  }

  pub fn set_action_error(&mut self, error: String) {
    self.error = Some(error);
    self.mode = Mode::List;
  }

  pub fn set_fetch_error(&mut self, error: Option<String>) {
    self.fetch_error = error;
  }

  pub fn back_to_list(&mut self) {
    self.mode = Mode::List;
    self.error = None;
  }

  fn conform_selection(&mut self) {
    if self.selected_index().is_none() {
      self.selected_heartbeat_id = self.heartbeats.first().map(|entry| entry.job.id.clone());
      self.mode = Mode::List;
    }
  }

  fn selected_index(&self) -> Option<usize> {
    let id = self.selected_heartbeat_id.as_deref()?;
    self.heartbeats.iter().position(|entry| entry.job.id == id)
  }

  fn available_actions(
    entry: &HeartbeatEntry,
  ) -> [(&'static str, HeartbeatAction, &'static str); ACTION_COUNT] {
    let toggle = if entry.job.is_active() {
      (
        "Pause heartbeat",
        HeartbeatAction::Pause,
        "Stop deliveries until resumed",
      )
    } else {
      (
        "Resume heartbeat",
        HeartbeatAction::Resume,
        "Continue scheduled deliveries",
      )
    };
    [
      toggle,
      (
        "Stop heartbeat",
        HeartbeatAction::Stop,
        "Permanently remove this heartbeat",
      ),
    ]
  }

  pub fn handle_key(&mut self, key: &str, kb: &KeybindingsManager) -> HeartbeatsPickerAction {
    if key == "ctrl+c" || kb.matches(key, "tui.select.cancel") {
      return HeartbeatsPickerAction::Close;
    }
    if kb.matches(key, "app.modal.back") {
      if self.mode == Mode::List {
        return HeartbeatsPickerAction::Close;
      }
      self.back_to_list();
      return HeartbeatsPickerAction::None;
    }
    if let Some(delta) = selection_step(kb, key) {
      self.move_selection(delta);
      return HeartbeatsPickerAction::None;
    }
    if (self.mode == Mode::List && kb.matches(key, "app.heartbeats.openSelected"))
      || kb.matches(key, "tui.select.confirm")
    {
      return self.confirm_selection();
    }
    HeartbeatsPickerAction::None
  }

  fn move_selection(&mut self, delta: isize) {
    let next = |index: usize, count: usize| {
      index
        .saturating_add_signed(delta)
        .min(count.saturating_sub(1))
    };
    match &mut self.mode {
      Mode::List => {
        let index = next(self.selected_index().unwrap_or(0), self.heartbeats.len());
        self.selected_heartbeat_id = self.heartbeats.get(index).map(|entry| entry.job.id.clone());
      }
      Mode::Detail { action_index } => *action_index = next(*action_index, ACTION_COUNT),
    }
  }

  fn confirm_selection(&mut self) -> HeartbeatsPickerAction {
    let Mode::Detail { action_index } = self.mode else {
      if self.selected_heartbeat_id.is_some() {
        self.mode = Mode::Detail { action_index: 0 };
      }
      return HeartbeatsPickerAction::None;
    };
    let entry = self.detail_entry();
    let (_, action, _) = Self::available_actions(entry)[action_index];
    HeartbeatsPickerAction::Manage {
      active_session_id: entry.job.active_session_id.clone(),
      job_id: entry.job.id.clone(),
      action,
    }
  }

  fn detail_entry(&self) -> &HeartbeatEntry {
    &self.heartbeats[self
      .selected_index()
      .expect("detail has a selected heartbeat")]
  }

  fn error_rows(&self) -> usize {
    2 * (usize::from(self.fetch_error.is_some()) + usize::from(self.error.is_some()))
  }

  fn visible_items(&self) -> usize {
    let reserved = LIST_FRAME_ROWS + self.error_rows();
    if self.viewport_rows <= reserved {
      return 0;
    }
    menu_list_layout(
      Some(self.viewport_rows),
      PREFERRED_VISIBLE,
      self.heartbeats.len(),
      reserved,
      1,
    )
  }

  #[must_use]
  pub fn render(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
    let (body, hint) = match self.mode {
      Mode::List => (self.render_list(theme, width), Self::list_hint(kb)),
      Mode::Detail { action_index } => (
        self.render_detail(theme, width, action_index),
        Self::detail_hint(kb),
      ),
    };
    let mut lines = self.finish_pane(body, theme, width, &hint);
    lines.truncate(self.viewport_rows.max(1));
    lines
  }

  fn render_list(&self, theme: &Theme, width: usize) -> Vec<Line> {
    let counts: Vec<(ThemeColor, String)> = self.status_counts();
    let mut lines = pane_header_lines(theme, width, "Heartbeats", &counts, None);
    if let Some(selected) = self.selected_index() {
      let columns = Columns::new(width, &self.heartbeats);
      lines.push(columns.header_row(theme, width));
      let visible = self.visible_items();
      let (start, end) = list_window(selected, self.heartbeats.len(), visible);
      let now = crate::agents::agents_view_state::now_ms();
      for (index, entry) in self.heartbeats[start..end].iter().enumerate() {
        let is_selected = start + index == selected;
        lines.push(columns.entry_row(theme, width, entry, is_selected, now));
      }
      if visible > 0 && visible < self.heartbeats.len() {
        lines.push(vec![
          Span::raw("  "),
          theme.fg_span(
            ThemeColor::Muted,
            format!("({}/{})", selected + 1, self.heartbeats.len()),
          ),
        ]);
      }
    } else {
      lines.push(vec![
        Span::raw("  "),
        theme.fg_span(ThemeColor::Muted, "No running or paused heartbeats"),
      ]);
    }
    lines
  }

  fn status_counts(&self) -> Vec<(ThemeColor, String)> {
    let active = self
      .heartbeats
      .iter()
      .filter(|entry| entry.job.is_active())
      .count();
    let paused = self.heartbeats.len() - active;
    let mut counts = Vec::new();
    if active > 0 {
      counts.push((ThemeColor::Success, format!("{active} active")));
    }
    if paused > 0 {
      counts.push((ThemeColor::Warning, format!("{paused} paused")));
    }
    counts
  }

  fn render_detail(&self, theme: &Theme, width: usize, action_index: usize) -> Vec<Line> {
    let entry = self.detail_entry();
    let name = entry
      .job
      .display_label()
      .unwrap_or_else(|| default_heartbeat_name(entry));
    let schedule = human_schedule(&entry.job.schedule_expression);
    let subtitle = format!("{schedule} - {}", entry.job.status);
    let mut lines = pane_header_lines(theme, width, name, &[], Some(&subtitle));
    let actions = Self::available_actions(entry);
    let pairs = detail_pairs(entry, schedule, crate::agents::agents_view_state::now_ms());
    let fixed = 4 + 1 + actions.len() + 3 + self.error_rows();
    let has_prompt = !entry.job.prompt.trim().is_empty();
    let mut pairs_rows = pairs.len().min(MAX_DETAIL_ROWS);
    if has_prompt {
      pairs_rows = pairs_rows.min(self.viewport_rows.saturating_sub(fixed + 4));
    }
    let prompt_budget = self
      .viewport_rows
      .saturating_sub(fixed + 1 + pairs_rows + 2);
    if prompt_budget > 0 && has_prompt {
      let prompt_width = width.saturating_sub(4).max(10);
      let prompt = crate::panels::menu_panel::scrub_controls(&entry.job.prompt);
      let wrapped = wrap_text(&prompt, prompt_width);
      lines.push(Vec::new());
      lines.push(vec![
        Span::raw("  "),
        theme.fg_span(ThemeColor::Dim, "Prompt".to_string()),
      ]);
      let clipped = wrapped.len() > prompt_budget && prompt_budget > 1;
      let shown = prompt_budget - usize::from(clipped);
      for line in wrapped.iter().take(shown) {
        let mut row = vec![Span::raw("  ")];
        row.extend(line.iter().cloned());
        lines.push(truncate_line(&row, width, ""));
      }
      if clipped {
        lines.push(vec![
          Span::raw("  "),
          theme.fg_span(ThemeColor::Dim, crate::render::glyphs::ELLIPSIS.to_string()),
        ]);
      }
    }
    if pairs_rows > 0 {
      lines.push(Vec::new());
      lines.extend(detail_block_lines(theme, width, &pairs[..pairs_rows]));
    }
    lines.push(Vec::new());
    for (index, (label, _, description)) in actions.iter().enumerate() {
      lines.push(action_row(
        theme,
        width,
        label,
        description,
        index == action_index,
      ));
    }
    lines
  }

  fn list_hint(kb: &KeybindingsManager) -> String {
    let mut open = kb.key_label_or("tui.select.confirm", "Enter");
    if let Some(detail) = kb.first_label("app.heartbeats.openSelected") {
      open.push('/');
      open.push_str(&detail);
    }
    let mut close = kb.key_label_or("tui.select.cancel", "Esc");
    if let Some(back) = kb.first_label("app.modal.back") {
      close = format!("{back}/{close}");
    }
    format!(
      "{}/{} move - {open} open - {close} close",
      kb.key_label_or("tui.select.up", crate::render::glyphs::KEY_UP),
      kb.key_label_or("tui.select.down", crate::render::glyphs::KEY_DOWN),
    )
  }

  fn detail_hint(kb: &KeybindingsManager) -> String {
    format!(
      "{}/{} move - {} run - {} back - {} close",
      kb.key_label_or("tui.select.up", crate::render::glyphs::KEY_UP),
      kb.key_label_or("tui.select.down", crate::render::glyphs::KEY_DOWN),
      kb.key_label_or("tui.select.confirm", "Enter"),
      kb.key_label_or("app.modal.back", crate::render::glyphs::KEY_LEFT),
      kb.key_label_or("tui.select.cancel", "Esc"),
    )
  }

  fn finish_pane(
    &self,
    mut lines: Vec<Line>,
    theme: &Theme,
    width: usize,
    hint: &str,
  ) -> Vec<Line> {
    if let Some(fetch_error) = &self.fetch_error {
      lines.push(Vec::new());
      let line = vec![
        Span::raw("  "),
        theme.fg_span(
          ThemeColor::Warning,
          format!("Heartbeat refresh failed: {}", single_line(fetch_error)),
        ),
      ];
      lines.push(truncate_line(&line, width, ""));
    }
    pane_footer(lines, theme, width, self.error.as_deref(), hint)
  }
}

#[cfg(test)]
mod tests;
