use eukhe_types::workflow::{WorkflowAgentStatus, WorkflowRunSnapshot, WorkflowRunState};
use serde::Deserialize;
use serde_json::Value;

use crate::input::keybindings::KeybindingsManager;
use crate::preferences::theme::Theme;
use crate::Line;

mod render;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(crate) struct AgentCounts {
  pub(crate) queued: u32,
  pub(crate) running: u32,
  pub(crate) done: u32,
  pub(crate) cached: u32,
  pub(crate) failed: u32,
  pub(crate) cancelled: u32,
}

impl AgentCounts {
  pub(crate) fn of(agents: &[eukhe_types::workflow::WorkflowAgent]) -> Self {
    let mut counts = Self::default();
    for agent in agents {
      let counter = match agent.status {
        WorkflowAgentStatus::Queued => &mut counts.queued,
        WorkflowAgentStatus::Running => &mut counts.running,
        WorkflowAgentStatus::Done => &mut counts.done,
        WorkflowAgentStatus::Cached => &mut counts.cached,
        WorkflowAgentStatus::Failed => &mut counts.failed,
        WorkflowAgentStatus::Cancelled => &mut counts.cancelled,
      };
      *counter += 1;
    }
    counts
  }
}

#[must_use]
pub fn parse_workflow_runs(data: &Value) -> Option<Vec<WorkflowRunSnapshot>> {
  let runs = data.get("runs")?.as_array()?;
  Some(
    runs
      .iter()
      .filter_map(|run| WorkflowRunSnapshot::deserialize(run).ok())
      .collect(),
  )
}

#[must_use]
pub fn running_runs(runs: &[WorkflowRunSnapshot]) -> usize {
  runs
    .iter()
    .filter(|run| run.state == WorkflowRunState::Running)
    .count()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkflowViewAction {
  None,
  OpenAgents,
  Cancel { run_id: String },
  Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cursor {
  run: usize,
  agent: usize,
}

#[derive(Debug)]
pub struct WorkflowView {
  runs: Vec<WorkflowRunSnapshot>,
  selected: Option<(String, u32)>,
  confirming: Option<String>,
  error: Option<String>,
  viewport_rows: usize,
}

impl WorkflowView {
  #[must_use]
  pub fn new(runs: Vec<WorkflowRunSnapshot>, viewport_rows: usize) -> Self {
    let mut view = Self {
      runs,
      selected: None,
      confirming: None,
      error: None,
      viewport_rows,
    };
    view.selected = view.cursor_key(view.first_cursor());
    view
  }

  pub fn apply_runs(&mut self, runs: Vec<WorkflowRunSnapshot>) {
    self.runs = runs;
    if self.cursor().is_none() {
      self.selected = self.cursor_key(self.first_cursor());
    }
    if let Some(run_id) = &self.confirming {
      let running = self
        .runs
        .iter()
        .any(|run| &run.run_id == run_id && run.state == WorkflowRunState::Running);
      if !running {
        self.confirming = None;
      }
    }
  }

  pub fn set_error(&mut self, error: Option<String>) {
    self.error = error.map(|text| crate::panels::menu_panel::scrub_controls(&text));
  }

  #[must_use]
  pub fn runs(&self) -> &[WorkflowRunSnapshot] {
    &self.runs
  }

  fn cursors(&self) -> Vec<Cursor> {
    self
      .runs
      .iter()
      .enumerate()
      .flat_map(|(run, snapshot)| {
        (0..snapshot.agents.len()).map(move |agent| Cursor { run, agent })
      })
      .collect()
  }

  fn first_cursor(&self) -> Option<Cursor> {
    self.cursors().first().copied()
  }

  fn cursor_key(&self, cursor: Option<Cursor>) -> Option<(String, u32)> {
    let cursor = cursor?;
    let run = self.runs.get(cursor.run)?;
    let agent = run.agents.get(cursor.agent)?;
    Some((run.run_id.clone(), agent.ordinal))
  }

  fn cursor(&self) -> Option<Cursor> {
    let (run_id, ordinal) = self.selected.as_ref()?;
    let run = self.runs.iter().position(|run| &run.run_id == run_id)?;
    let agent = self.runs[run]
      .agents
      .iter()
      .position(|agent| agent.ordinal == *ordinal)?;
    Some(Cursor { run, agent })
  }

  fn selected_run(&self) -> Option<&WorkflowRunSnapshot> {
    self
      .cursor()
      .and_then(|cursor| self.runs.get(cursor.run))
      .or_else(|| self.runs.first())
  }

  fn step(&mut self, delta: isize) {
    let cursors = self.cursors();
    if cursors.is_empty() {
      return;
    }
    let current = self
      .cursor()
      .and_then(|cursor| cursors.iter().position(|candidate| *candidate == cursor))
      .unwrap_or(0);
    let last = cursors.len() - 1;
    let next = match delta {
      ..0 => current.saturating_sub(1),
      0 => current,
      1.. => (current + 1).min(last),
    };
    self.selected = self.cursor_key(Some(cursors[next]));
  }

  pub fn handle_key(&mut self, key: &str, kb: &KeybindingsManager) -> WorkflowViewAction {
    if let Some(run_id) = self.confirming.take() {
      if key == "y" {
        return WorkflowViewAction::Cancel { run_id };
      }
      return WorkflowViewAction::None;
    }
    if key == "ctrl+c" || kb.matches(key, "tui.select.cancel") {
      return WorkflowViewAction::Close;
    }
    if kb.matches(key, "tui.select.up") {
      self.step(-1);
      return WorkflowViewAction::None;
    }
    if kb.matches(key, "tui.select.down") {
      self.step(1);
      return WorkflowViewAction::None;
    }
    if kb.matches(key, "tui.select.confirm") {
      return if self.cursor().is_some() {
        WorkflowViewAction::OpenAgents
      } else {
        WorkflowViewAction::None
      };
    }
    if key == "c" {
      if let Some(run) = self
        .selected_run()
        .filter(|run| run.state == WorkflowRunState::Running)
      {
        self.confirming = Some(run.run_id.clone());
      }
    }
    WorkflowViewAction::None
  }

  #[must_use]
  pub fn render(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
    render::render(self, theme, width, kb)
  }
}

#[must_use]
pub fn agent_style(
  status: WorkflowAgentStatus,
) -> (&'static str, crate::preferences::theme::ThemeColor) {
  match status {
    WorkflowAgentStatus::Queued => (
      crate::render::glyphs::DOT_HALF,
      crate::preferences::theme::ThemeColor::Dim,
    ),
    WorkflowAgentStatus::Running => (
      crate::render::glyphs::DOT_ON,
      crate::preferences::theme::ThemeColor::Accent,
    ),
    WorkflowAgentStatus::Done => (
      crate::render::glyphs::DONE,
      crate::preferences::theme::ThemeColor::Success,
    ),
    WorkflowAgentStatus::Cached => (
      crate::render::glyphs::CACHED,
      crate::preferences::theme::ThemeColor::Success,
    ),
    WorkflowAgentStatus::Failed => (
      crate::render::glyphs::FAIL,
      crate::preferences::theme::ThemeColor::Error,
    ),
    WorkflowAgentStatus::Cancelled => (
      crate::render::glyphs::CANCELLED,
      crate::preferences::theme::ThemeColor::Warning,
    ),
  }
}
