use eukhe_types::workflow::{
  WorkflowAgent, WorkflowAgentStatus, WorkflowPhaseState, WorkflowRunSnapshot, WorkflowRunState,
};

use super::{agent_style, WorkflowView};
use crate::input::keybindings::KeybindingsManager;
use crate::panels::menu_panel::scrub_controls;
use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::width::truncate_line;
use crate::{Line, Span};

const LOG_ROWS: usize = 5;

fn state_text(state: &WorkflowRunState) -> (String, ThemeColor) {
  match state {
    WorkflowRunState::Running => ("running".to_owned(), ThemeColor::Accent),
    WorkflowRunState::Done => ("done".to_owned(), ThemeColor::Success),
    WorkflowRunState::Failed { error } => (
      format!("failed: {}", scrub_controls(error)),
      ThemeColor::Error,
    ),
    WorkflowRunState::Cancelled => ("cancelled".to_owned(), ThemeColor::Warning),
  }
}

fn agent_row(theme: &Theme, agent: &WorkflowAgent, selected: bool, indent: &str) -> Line {
  let marker = if selected {
    crate::render::glyphs::POINTER
  } else {
    " "
  };
  let (glyph, color) = agent_style(agent.status);
  let mut row = vec![
    Span::raw(format!("{indent}{marker} ")),
    theme.fg_span(color, glyph),
    Span::raw(" "),
  ];
  let label = theme.fg_span(ThemeColor::Text, scrub_controls(&agent.label));
  row.push(if selected { theme.bold(label) } else { label });
  if let Some(note) = &agent.note {
    row.push(theme.fg_span(ThemeColor::Muted, format!("  {}", scrub_controls(note))));
  }
  row
}

fn agent_summary(agents: &[WorkflowAgent]) -> String {
  let (mut pending, mut running, mut done, mut cached, mut failed, mut cancelled) =
    (0_usize, 0_usize, 0_usize, 0_usize, 0_usize, 0_usize);
  for agent in agents {
    match agent.status {
      WorkflowAgentStatus::Queued => pending += 1,
      WorkflowAgentStatus::Running => running += 1,
      WorkflowAgentStatus::Done => done += 1,
      WorkflowAgentStatus::Cached => cached += 1,
      WorkflowAgentStatus::Failed => failed += 1,
      WorkflowAgentStatus::Cancelled => cancelled += 1,
    }
  }
  format!(
    "{pending} pending  {running} running  {done} done  {cached} cached  {failed} failed  {cancelled} cancelled"
  )
}

fn run_panel(
  theme: &Theme,
  run: &WorkflowRunSnapshot,
  selected: Option<usize>,
  rows: &mut Vec<Line>,
) -> Option<usize> {
  let (state, color) = state_text(&run.state);
  rows.push(vec![
    Span::raw("  "),
    theme.bold(theme.fg_span(ThemeColor::Text, scrub_controls(&run.name))),
    theme.fg_span(
      ThemeColor::Muted,
      format!(
        "  {} | {} at once | {} agents | ",
        run.size.as_str(),
        run.concurrency,
        run.agents.len()
      ),
    ),
    theme.fg_span(color, state),
  ]);
  rows.push(vec![
    Span::raw("  "),
    theme.fg_span(ThemeColor::Muted, agent_summary(&run.agents)),
  ]);
  rows.push(vec![
    Span::raw("  "),
    theme.fg_span(
      ThemeColor::Dim,
      format!("run {}  {}", run.run_id, scrub_controls(&run.description)),
    ),
  ]);
  let mut focus = None;
  let mut push_agent = |rows: &mut Vec<Line>, position, agent: &WorkflowAgent| {
    let active = selected == Some(position);
    if active {
      focus = Some(rows.len());
    }
    rows.push(agent_row(theme, agent, active, "    "));
  };
  for phase in &run.phases {
    let (glyph, color) = match phase.state {
      WorkflowPhaseState::Done => (crate::render::glyphs::DONE, ThemeColor::Success),
      WorkflowPhaseState::Active => (crate::render::glyphs::DOT_ON, ThemeColor::Accent),
      WorkflowPhaseState::Pending => (crate::render::glyphs::DOT_HALF, ThemeColor::Dim),
    };
    rows.push(vec![
      Span::raw("  "),
      theme.fg_span(color, glyph),
      Span::raw(" "),
      theme.fg_span(ThemeColor::Text, scrub_controls(&phase.title)),
    ]);
    for (position, agent) in run.agents.iter().enumerate() {
      if agent.phase.as_deref() == Some(phase.title.as_str()) {
        push_agent(rows, position, agent);
      }
    }
  }
  let unphased: Vec<(usize, &WorkflowAgent)> = run
    .agents
    .iter()
    .enumerate()
    .filter(|(_, agent)| {
      !run
        .phases
        .iter()
        .any(|phase| agent.phase.as_deref() == Some(phase.title.as_str()))
    })
    .collect();
  if !unphased.is_empty() {
    if !run.phases.is_empty() {
      rows.push(vec![
        Span::raw("  "),
        theme.fg_span(ThemeColor::Muted, "other agents"),
      ]);
    }
    for (position, agent) in unphased {
      push_agent(rows, position, agent);
    }
  }
  let skip = run.logs.len().saturating_sub(LOG_ROWS);
  for line in run.logs.iter().skip(skip) {
    rows.push(vec![
      Span::raw("    "),
      theme.fg_span(ThemeColor::Dim, format!("log: {}", scrub_controls(line))),
    ]);
  }
  focus
}

fn hint(kb: &KeybindingsManager) -> String {
  format!(
    "{}/{} move - {} agents view - c cancel run - {} close",
    kb.key_label_or("tui.select.up", "up"),
    kb.key_label_or("tui.select.down", "down"),
    kb.key_label_or("tui.select.confirm", "enter"),
    kb.key_label_or("tui.select.cancel", "esc"),
  )
}

pub(super) fn render(
  view: &WorkflowView,
  theme: &Theme,
  width: usize,
  kb: &KeybindingsManager,
) -> Vec<Line> {
  let mut panels: Vec<Line> = vec![vec![
    Span::raw("  "),
    theme.fg_span(ThemeColor::Accent, "Workflows"),
  ]];
  if view.runs.is_empty() {
    panels.push(vec![Span::raw("")]);
    panels.push(vec![
      Span::raw("  "),
      theme.fg_span(ThemeColor::Text, "No workflow runs in this session."),
    ]);
    panels.push(vec![
      Span::raw("  "),
      theme.fg_span(ThemeColor::Muted, "Start one: /workflow <request>"),
    ]);
  }
  let cursor = view.cursor();
  let mut focus = None;
  for (index, run) in view.runs.iter().enumerate() {
    panels.push(vec![Span::raw("")]);
    let start = panels.len();
    let selected = cursor
      .filter(|cursor| cursor.run == index)
      .map(|cursor| cursor.agent);
    if let Some(row) = run_panel(theme, run, selected, &mut panels) {
      focus = Some((start, row));
    }
  }
  let budget = view.viewport_rows.max(1);
  let mut chrome: Vec<Line> = Vec::new();
  if let Some(error) = view
    .error
    .as_ref()
    .filter(|_| budget > 1 + usize::from(view.confirming.is_some()))
  {
    chrome.push(vec![
      Span::raw("  "),
      theme.fg_span(ThemeColor::Error, format!("Error: {error}")),
    ]);
  }
  if let Some(run_id) = &view.confirming {
    chrome.push(vec![
      Span::raw("  "),
      theme.fg_span(
        ThemeColor::Warning,
        format!(
          "Cancel this run ({})? y: cancel, any other key: keep",
          scrub_controls(run_id)
        ),
      ),
    ]);
  } else if budget > chrome.len() + 1 {
    chrome.push(vec![
      Span::raw("  "),
      theme.fg_span(ThemeColor::Dim, hint(kb)),
    ]);
  }
  let panel_budget = budget - chrome.len();
  if panels.len() > panel_budget {
    let start = focus.map_or(0, |(header, row)| {
      header.max((row + 1).saturating_sub(panel_budget))
    });
    panels.drain(..start.min(panels.len() - panel_budget));
    panels.truncate(panel_budget);
  } else if panels.len() < panel_budget && !chrome.is_empty() {
    panels.push(vec![Span::raw("")]);
  }
  panels.extend(chrome);
  panels
    .into_iter()
    .map(|row| truncate_line(&row, width, ""))
    .collect()
}
