use serde_json::Value;

use crate::input::keybindings::KeybindingsManager;
use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::width::truncate_line;
use crate::{Line, Span};

mod diagram;
#[cfg(test)]
mod tests;

use diagram::{
  edge_marker, node_glyph, run_state_color, FactoryNodeState, FactoryState, FactoryTransition,
  FactoryUsage,
};

pub const FACTORY_WATCH_TICK_MS: u64 = 2_000;

pub const MILESTONE_TAIL: usize = 3;

#[derive(Debug, Clone, PartialEq)]
pub struct FactoryRunSnapshot {
  pub run_id: String,
  pub spec_id: String,
  pub name: Option<String>,
  pub state: Option<String>,
  pub elapsed_ms: u64,
  pub budget_limit_ms: Option<u64>,
  pub usage: Option<FactoryUsage>,
  pub states: Vec<FactoryState>,
  pub transitions: Vec<FactoryTransition>,
  pub last_fired: Vec<FactoryTransition>,
  pub milestones: Vec<String>,
  pub nodes: std::collections::HashMap<String, FactoryNodeState>,
}

impl FactoryRunSnapshot {
  #[must_use]
  pub fn display_name(&self) -> String {
    self
      .name
      .clone()
      .filter(|name| !name.trim().is_empty())
      .unwrap_or_else(|| self.spec_id.clone())
  }

  #[must_use]
  pub fn signature(&self) -> String {
    let mut parts = vec![self.state.clone().unwrap_or_default()];
    for state in &self.states {
      let node = self.nodes.get(&state.id);
      parts.push(state.id.clone());
      parts.push(node.map_or_else(|| "pending".to_string(), FactoryNodeState::signature));
    }
    for edge in &self.last_fired {
      parts.push(format!("{}->{}", edge.edge_label(), edge.to));
    }
    parts.join("|")
  }

  #[must_use]
  pub fn active_state_ids(&self) -> Vec<String> {
    self
      .states
      .iter()
      .filter(|state| {
        self
          .nodes
          .get(&state.id)
          .is_some_and(FactoryNodeState::is_active)
      })
      .map(|state| state.id.clone())
      .collect()
  }

  #[must_use]
  pub fn children_in_flight(&self) -> bool {
    self.usage.as_ref().is_some_and(|usage| usage.running > 0)
  }

  #[must_use]
  pub fn is_live(&self) -> bool {
    matches!(
      self.state.as_deref(),
      Some("running" | "stopping" | "paused")
    ) || self.children_in_flight()
  }

  fn actions(&self) -> &'static [FactoryAction] {
    if self.run_id.is_empty() || !self.is_live() {
      &[]
    } else if self.state.as_deref() == Some("paused") {
      &[FactoryAction::Resume, FactoryAction::Stop]
    } else {
      &[FactoryAction::Stop]
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactoryAction {
  Stop,
  Resume,
}

impl FactoryAction {
  #[must_use]
  pub fn label(self) -> &'static str {
    match self {
      Self::Stop => "Stop the run",
      Self::Resume => "Resume the run",
    }
  }
}

#[must_use]
pub fn parse_factory_runs(data: &Value) -> Vec<FactoryRunSnapshot> {
  let Some(runs) = data.get("runs").and_then(Value::as_array) else {
    return Vec::new();
  };
  let mut parsed: Vec<FactoryRunSnapshot> = runs.iter().filter_map(parse_run).collect();
  parsed.reverse();
  parsed
}

#[must_use]
pub fn factory_reply_lists_runs(data: &Value) -> bool {
  data.get("runs").is_some_and(Value::is_array)
}

pub const MALFORMED_REPLY_ERROR: &str = "malformed factory reply (no runs list)";

fn opt_string(value: Option<&Value>) -> Option<&str> {
  value
    .and_then(Value::as_str)
    .filter(|text| !text.is_empty())
}

fn scrubbed_string(value: Option<&Value>) -> Option<String> {
  opt_string(value).map(crate::panels::menu_panel::scrub_controls)
}

fn get_either<'a>(value: &'a Value, snake: &str, camel: &str) -> Option<&'a Value> {
  value.get(snake).or_else(|| value.get(camel))
}

fn parse_run(run: &Value) -> Option<FactoryRunSnapshot> {
  let run_id = opt_string(get_either(run, "run_id", "runId")).unwrap_or_default();
  let spec_id = scrubbed_string(get_either(run, "spec_id", "specId")).unwrap_or_default();
  if run_id.is_empty() && spec_id.is_empty() {
    return None;
  }
  let machine = run.get("machine")?;
  let states = machine
    .get("states")
    .and_then(Value::as_array)
    .map_or_default(|states| states.iter().filter_map(FactoryState::parse).collect());
  let parse_transitions = |rows: Option<&Value>| {
    rows
      .and_then(Value::as_array)
      .map_or_default(|rows| rows.iter().filter_map(FactoryTransition::parse).collect())
  };
  let mut nodes = std::collections::HashMap::new();
  for node in run
    .get("nodes")
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
  {
    if let (Some(id), Some(node)) = (
      scrubbed_string(node.get("id")),
      FactoryNodeState::parse(node),
    ) {
      nodes.insert(id, node);
    }
  }
  let milestones = run
    .get("events")
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
    .filter(|event| event.get("kind").and_then(Value::as_str) == Some("milestone"))
    .filter_map(|event| scrubbed_string(event.get("milestone")))
    .collect();
  Some(FactoryRunSnapshot {
    run_id: run_id.to_string(),
    spec_id,
    name: scrubbed_string(run.get("name")),
    state: scrubbed_string(run.get("state")),
    elapsed_ms: get_either(run, "elapsed_ms", "elapsedMs")
      .and_then(Value::as_u64)
      .unwrap_or_default(),
    budget_limit_ms: run
      .get("budget")
      .and_then(|budget| get_either(budget, "limit_ms", "limitMs"))
      .and_then(Value::as_u64),
    usage: FactoryUsage::parse(run.get("usage")),
    states,
    transitions: parse_transitions(machine.get("transitions")),
    last_fired: parse_transitions(get_either(run, "last_fired", "lastFired")),
    milestones,
    nodes,
  })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FactoryViewAction {
  None,
  Stop { run_id: String },
  Resume { run_id: String },
  Close,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Mode {
  Feed,
  Actions {
    run_id: String,
    action: FactoryAction,
  },
}

#[derive(Debug)]
pub struct FactoryView {
  runs: Vec<FactoryRunSnapshot>,
  recent_change: Vec<bool>,
  selected: usize,
  mode: Mode,
  error: Option<String>,
  viewport_rows: usize,
}

impl FactoryView {
  #[must_use]
  pub fn new(runs: Vec<FactoryRunSnapshot>, viewport_rows: usize) -> Self {
    let recent_change = vec![false; runs.len()];
    Self {
      runs,
      recent_change,
      selected: 0,
      mode: Mode::Feed,
      error: None,
      viewport_rows,
    }
  }

  #[must_use]
  pub fn available_actions(run: &FactoryRunSnapshot) -> Vec<FactoryAction> {
    run.actions().to_vec()
  }

  #[must_use]
  pub fn from_reply(data: &Value, viewport_rows: usize) -> Self {
    let mut view = Self::new(parse_factory_runs(data), viewport_rows);
    if !factory_reply_lists_runs(data) {
      view.set_error(Some(MALFORMED_REPLY_ERROR.to_string()));
    }
    view
  }

  pub fn apply_runs(&mut self, runs: Vec<FactoryRunSnapshot>) -> bool {
    let mut changed = false;
    let mut recent_change = Vec::with_capacity(runs.len());
    for run in &runs {
      let is_new = self
        .runs
        .iter()
        .find(|old| old.run_id == run.run_id)
        .is_some_and(|old| old.signature() != run.signature());
      recent_change.push(is_new);
      changed |= is_new;
    }
    let selected = self
      .selected_run()
      .and_then(|previous| runs.iter().position(|run| run.run_id == previous.run_id));
    self.selected = selected.unwrap_or_default();
    self.runs = runs;
    self.recent_change = recent_change;
    if let Mode::Actions { action, .. } = &mut self.mode {
      let offered = selected.map_or(&[][..], |index| self.runs[index].actions());
      if let Some(first) = offered.first() {
        if !offered.contains(action) {
          *action = *first;
        }
      } else {
        self.mode = Mode::Feed;
      }
    }
    changed
  }

  #[must_use]
  pub fn selected_run(&self) -> Option<&FactoryRunSnapshot> {
    self.runs.get(self.selected)
  }

  pub fn set_error(&mut self, error: Option<String>) {
    self.error = error.map(|text| crate::panels::menu_panel::scrub_controls(&text));
  }

  #[must_use]
  pub fn handle_key(&mut self, key: &str, kb: &KeybindingsManager) -> FactoryViewAction {
    if key == "ctrl+c" || kb.matches(key, "tui.select.cancel") {
      if self.mode != Mode::Feed {
        self.mode = Mode::Feed;
        return FactoryViewAction::None;
      }
      return FactoryViewAction::Close;
    }
    if kb.matches(key, "tui.select.up") {
      self.move_selection(-1);
    } else if kb.matches(key, "tui.select.down") {
      self.move_selection(1);
    } else if kb.matches(key, "tui.select.confirm") {
      return self.confirm_selection();
    }
    FactoryViewAction::None
  }

  fn move_selection(&mut self, delta: isize) {
    let step = |current: usize, len: usize| {
      current
        .saturating_add_signed(delta)
        .min(len.saturating_sub(1))
    };
    match &mut self.mode {
      Mode::Feed => self.selected = step(self.selected, self.runs.len()),
      Mode::Actions { run_id, action } => {
        let actions = Self::actions_for(&self.runs, run_id);
        if let Some(current) = actions.iter().position(|candidate| candidate == action) {
          *action = actions[step(current, actions.len())];
        }
      }
    }
  }

  fn actions_for(runs: &[FactoryRunSnapshot], run_id: &str) -> &'static [FactoryAction] {
    runs
      .iter()
      .find(|run| run.run_id == run_id)
      .map_or(&[], FactoryRunSnapshot::actions)
  }

  fn open_actions(run: &FactoryRunSnapshot) -> Option<Mode> {
    let action = *run.actions().first()?;
    Some(Mode::Actions {
      run_id: run.run_id.clone(),
      action,
    })
  }

  fn confirm_selection(&mut self) -> FactoryViewAction {
    match std::mem::replace(&mut self.mode, Mode::Feed) {
      Mode::Feed => {
        self.mode = self
          .selected_run()
          .and_then(Self::open_actions)
          .unwrap_or(Mode::Feed);
        FactoryViewAction::None
      }
      Mode::Actions { run_id, action } => {
        if Self::actions_for(&self.runs, &run_id).contains(&action) {
          match action {
            FactoryAction::Stop => FactoryViewAction::Stop { run_id },
            FactoryAction::Resume => FactoryViewAction::Resume { run_id },
          }
        } else {
          FactoryViewAction::None
        }
      }
    }
  }

  #[must_use]
  pub fn render(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
    let mut panels: Vec<Line> = Vec::new();
    let mut panel_starts = Vec::with_capacity(self.runs.len());
    if self.runs.is_empty() {
      panels.push(vec![Span::raw("")]);
      panels.push(vec![
        Span::raw("  "),
        theme.fg_span(ThemeColor::Text, "No live factory runs."),
      ]);
      panels.push(vec![
        Span::raw("  "),
        theme.fg_span(
          ThemeColor::Muted,
          "Start one from the conversation: await rlm.factory.run('<spec_id>')",
        ),
      ]);
    }
    for (index, run) in self.runs.iter().enumerate() {
      if index > 0 {
        panels.push(vec![Span::raw("")]);
      }
      panel_starts.push(panels.len());
      self.render_panel(theme, width, run, index, &mut panels);
    }
    let mut chrome = Vec::new();
    let (focus, labels) = match &self.mode {
      Mode::Feed => (self.selected, ("move", "actions", "close")),
      Mode::Actions { run_id, action } => {
        let index = self
          .runs
          .iter()
          .position(|run| &run.run_id == run_id)
          .unwrap_or(self.selected);
        chrome = Self::action_block(theme, &self.runs[index], *action);
        (index, ("action", "run", "back"))
      }
    };
    if let Some(error) = &self.error {
      chrome.push(vec![Span::raw("")]);
      chrome.push(vec![
        Span::raw("  "),
        theme.fg_span(ThemeColor::Error, format!("Error: {error}")),
      ]);
    }
    chrome.push(vec![Span::raw("")]);
    chrome.push(vec![
      Span::raw("  "),
      theme.fg_span(ThemeColor::Dim, Self::hint(kb, labels)),
    ]);
    let budget = self.viewport_rows.max(1);
    let panel_budget = budget.saturating_sub(chrome.len());
    let focus_start = panel_starts.get(focus).copied().unwrap_or_default();
    if focus_start >= panel_budget {
      panels.drain(..focus_start);
    }
    panels.truncate(panel_budget);
    let skip = chrome.len().saturating_sub(budget);
    panels
      .into_iter()
      .chain(chrome.into_iter().skip(skip))
      .map(|row| truncate_line(&row, width, ""))
      .collect()
  }

  fn hint(kb: &KeybindingsManager, (arrows, enter, esc): (&str, &str, &str)) -> String {
    format!(
      "{}/{} {arrows} - {} {enter} - {} {esc}",
      kb.key_label_or("tui.select.up", crate::render::glyphs::KEY_UP),
      kb.key_label_or("tui.select.down", crate::render::glyphs::KEY_DOWN),
      kb.key_label_or("tui.select.confirm", "Enter"),
      kb.key_label_or("tui.select.cancel", "Esc"),
    )
  }

  fn action_block(theme: &Theme, run: &FactoryRunSnapshot, action: FactoryAction) -> Vec<Line> {
    let mut rows = vec![vec![Span::raw("")]];
    let mut header: Line = vec![Span::raw("  ")];
    header.push(theme.fg_span(ThemeColor::ToolTitle, "actions: "));
    header.push(theme.fg_span(ThemeColor::Text, run.display_name()));
    rows.push(header);
    for &offered in run.actions() {
      let (marker, color) = if offered == action {
        ("> ", ThemeColor::Text)
      } else {
        ("  ", ThemeColor::Muted)
      };
      rows.push(vec![
        Span::raw("  "),
        Span::raw(marker),
        theme.fg_span(color, offered.label()),
      ]);
    }
    rows
  }

  fn render_panel(
    &self,
    theme: &Theme,
    width: usize,
    run: &FactoryRunSnapshot,
    index: usize,
    rows: &mut Vec<Line>,
  ) {
    let selected = index == self.selected;
    let changed = self.recent_change[index];
    let mut header: Line = vec![Span::raw(if selected { "> " } else { "  " })];
    header.push(theme.fg_span(ThemeColor::ToolTitle, "factory: "));
    header.push(theme.fg_span(ThemeColor::Text, run.display_name()));
    let run_state = run.state.as_deref();
    let state_text = run_state.unwrap_or("not running");
    header.push(theme.fg_span(run_state_color(run_state), format!(" -- {state_text}")));
    if changed {
      header.push(theme.fg_span(ThemeColor::Accent, "  * changed"));
    }
    let stats = vec![
      Span::raw("  "),
      theme.fg_span(ThemeColor::Muted, Self::stats_line(run)),
    ];
    rows.push(header);
    rows.push(truncate_line(&stats, width, ""));
    rows.push(vec![Span::raw("")]);
    Self::render_diagram(theme, run, rows);
    if !run.milestones.is_empty() {
      let start = run.milestones.len().saturating_sub(MILESTONE_TAIL);
      let tail = run.milestones[start..].join(crate::render::glyphs::SEP);
      rows.push(vec![
        Span::raw("  "),
        theme.fg_span(ThemeColor::MdQuote, "milestones: "),
        theme.fg_span(ThemeColor::Muted, tail),
      ]);
    }
  }

  fn stats_line(run: &FactoryRunSnapshot) -> String {
    let elapsed = format_duration(run.elapsed_ms);
    let budget = if let Some(limit) = run.budget_limit_ms {
      format!("budget {}/{}", elapsed, format_duration(limit))
    } else {
      format!("elapsed {elapsed}")
    };
    let mut parts = vec![budget];
    let running = if let Some(usage) = &run.usage {
      parts.push(format!(
        "{}/{} parallel",
        usage.running.min(usage.max_parallel),
        usage.max_parallel
      ));
      parts.push(format!("{} settled", usage.settled));
      parts.push(format!("{} transitions", usage.transitions_fired));
      usage.running
    } else {
      0
    };
    let queued = run
      .nodes
      .values()
      .map(FactoryNodeState::queued_agents)
      .sum::<u64>();
    parts.push(format!("{running} running - {queued} queued"));
    parts.join(crate::render::glyphs::SEP)
  }

  fn render_diagram(theme: &Theme, run: &FactoryRunSnapshot, rows: &mut Vec<Line>) {
    let order: Vec<&str> = run.states.iter().map(|state| state.id.as_str()).collect();
    let position = |id: &str| order.iter().position(|candidate| *candidate == id);
    for state in &run.states {
      let node = run.nodes.get(&state.id);
      let (glyph, color) = match node {
        Some(node) if node.is_active() => node_glyph("running"),
        Some(node) => node_glyph(&node.status),
        None => (crate::render::glyphs::DOT_OFF, ThemeColor::Dim),
      };
      let mut row: Line = vec![
        Span::raw("   "),
        theme.fg_span(color, glyph.to_string()),
        Span::raw(" "),
        theme.fg_span(color, state.id.clone()),
      ];
      if let Some(node) = node {
        let occupancy = node.occupancy_label();
        if !occupancy.is_empty() {
          row.push(theme.fg_span(color, format!(" ({occupancy})")));
        }
      }
      if let Some(subagent) = &state.subagent {
        row.push(theme.fg_span(ThemeColor::Dim, format!(" ({subagent})")));
      }
      let status_text = node.map_or_else(|| "pending".to_string(), |node| node.status_line(state));
      row.push(theme.fg_span(color, format!("  {status_text}")));
      if state.entry {
        row.push(theme.fg_span(ThemeColor::Dim, "  [entry]".to_string()));
      }
      rows.push(row);
      for edge in run
        .transitions
        .iter()
        .filter(|edge| edge.from.last() == Some(&state.id))
      {
        let fired = run
          .last_fired
          .iter()
          .any(|candidate| candidate.matches(edge));
        let (marker, marker_color) = edge_marker(edge, &order, position);
        let mut row: Line = vec![Span::raw("   "), Span::raw("| ")];
        let color = if fired {
          row.push(theme.fg_span(ThemeColor::Success, crate::render::glyphs::FIRED));
          ThemeColor::Success
        } else {
          marker_color
        };
        row.push(theme.fg_span(color, format!("{marker}{} ", crate::render::glyphs::ARROW)));
        row.push(theme.fg_span(ThemeColor::MdLink, edge.to.clone()));
        if edge.from.len() > 1 {
          row.push(theme.fg_span(ThemeColor::Dim, format!(" (join: {})", edge.edge_label())));
        }
        if let Some(guard) = &edge.when {
          row.push(theme.fg_span(ThemeColor::Dim, format!(" when {guard}")));
        }
        rows.push(row);
      }
    }
  }
}

fn format_duration(ms: u64) -> String {
  let seconds = ms / 1_000;
  if seconds < 60 {
    format!("{seconds}s")
  } else if seconds < 3_600 {
    format!("{}m{:02}s", seconds / 60, seconds % 60)
  } else {
    format!("{}h{:02}m", seconds / 3_600, (seconds % 3_600) / 60)
  }
}
