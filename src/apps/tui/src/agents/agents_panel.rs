use std::time::{Duration, Instant};

use serde_json::Value;

use eukhe_types::daemon::agent_roster::{AgentRosterStatus, ModelAdmission};
use eukhe_types::daemon::agent_tree::{TreeRole, TreeStatus};
use eukhe_types::daemon::{
  CurrentTool, RetryWait, SessionWorker, WaitingJob, WaitingJobKind, WorkerRunState,
};
use eukhe_types::job::JobId;
use eukhe_types::workflow::{WorkflowPhaseState, WorkflowRunSnapshot, WorkflowRunState};

use crate::agents::agents_view_state::iso_to_unix_ms;
use crate::agents::subagents::{entry_status, SessionIdentity};
use crate::agents::swarm_block::{family_members, live_trees, roster_lines, RosterLine};
use crate::panels::bash_view::BashActivity;
use crate::preferences::theme::{Theme, ThemeColor};
use crate::render::glyphs::{ARROW, DOT_HALF, DOT_OFF, ELLIPSIS, FAIL, OK, SEP, WARN};
use crate::render::style::Modifier;
use crate::render::width::{char_width, line_width, str_width, truncate_line, truncate_middle};
use crate::status::activity::{AgentActivity, QuotaPark, TurnPhase};
use crate::status::chrome::{format_token_count, ContextUsage};
use crate::transcript::chat::{format_working_elapsed, working_icon_frame};
use crate::transcript::memory_block::one_line;
use crate::{Line, Span};

pub const DEFAULT_STUCK_AFTER_SECS: u64 = 60;

pub const COLLAPSED_ROWS: usize = 3;

pub const SLOW_TOOL_SECS: u64 = 5;

const CONTEXT_WARN_PERCENT: f64 = 90.0;

pub const SCOPE_COLS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PinnedAgents {
  Off,
  #[default]
  Collapsed,
  Full,
}

impl PinnedAgents {
  #[must_use]
  pub fn parse(text: &str) -> Self {
    match text {
      "off" => Self::Off,
      "full" => Self::Full,
      _ => Self::Collapsed,
    }
  }

  #[must_use]
  pub fn toggled(self) -> Self {
    match self {
      Self::Collapsed => Self::Full,
      Self::Full | Self::Off => Self::Collapsed,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRun {
  pub name: String,
  pub started_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentRow {
  pub line: RosterLine,
  pub status: TreeStatus,
  pub role: Option<TreeRole>,
  pub scope: Vec<String>,
  pub elapsed_secs: Option<u64>,
  pub activity: AgentActivity,
  pub tool: Option<ToolRun>,
  pub retry: Option<RetryWait>,
  pub context: Option<ContextUsage>,
  pub cost: Option<f64>,
  pub heard_ms: Option<u64>,
  pub worker: Option<WorkerRunState>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobRow {
  Bash {
    command: String,
    started_ms: Option<u64>,
  },
  Session {
    kind: WaitingJobKind,
    id: JobId,
    label: String,
    started_ms: Option<u64>,
  },
  Workflow {
    name: String,
    phase: Option<String>,
    done: u32,
    failed: u32,
    spawned: u32,
    concurrency: u32,
    running: u32,
    queued: u32,
    cached: u32,
    cancelled: u32,
  },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AgentsPanel {
  pub agents: Vec<AgentRow>,
  pub jobs: Vec<JobRow>,
  pub running_direct: usize,
  pub running_nested: usize,
  pub queued: usize,
  pub pending_reports: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExpandReach<'a> {
  Focused,
  AfterFocus(&'a str),
  Blocked,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PanelView<'a> {
  pub(crate) mode: PinnedAgents,
  pub(crate) stuck_after_secs: u64,
  pub(crate) focused: bool,
  pub(crate) open_key: &'a str,
  pub(crate) expand_key: &'a str,
  pub(crate) expand_reach: ExpandReach<'a>,
  pub(crate) frame: usize,
  pub(crate) now: Instant,
  pub(crate) now_ms: u64,
}

impl AgentsPanel {
  #[must_use]
  pub(crate) fn build(
    roster: &[Value],
    root: &SessionIdentity,
    sources: &PanelSources<'_>,
    anchor: Instant,
    anchor_ms: u64,
  ) -> Self {
    let mut workers = std::collections::HashMap::new();
    for worker in sources.workers {
      workers.insert(
        ("activeSessionId", worker.active_session_id.as_str()),
        worker.state,
      );
      workers.insert(("sessionId", worker.session_id.as_str()), worker.state);
    }
    let worker_state = |entry: &Value| {
      let summary = &entry["summary"];
      ["activeSessionId", "sessionId"]
        .into_iter()
        .find_map(|field| {
          workers
            .get(&(field, summary.get(field)?.as_str()?))
            .copied()
        })
    };
    let status = |entry: &Value| match worker_state(entry) {
      Some(WorkerRunState::Running | WorkerRunState::Paused | WorkerRunState::Idle) => {
        Some(TreeStatus::Running)
      }
      Some(WorkerRunState::Finished) => Some(TreeStatus::Finished),
      Some(WorkerRunState::Failed) => Some(TreeStatus::Failed),
      Some(WorkerRunState::Cancelled | WorkerRunState::Stopped) => Some(TreeStatus::Cancelled),
      None => is_live(entry).then_some(TreeStatus::Running),
    };
    let family = family_members(roster, root);
    let shown = live_trees(&family, |member| {
      status(member.entry) == Some(TreeStatus::Running)
    });
    let mut running_children = vec![0; shown.len()];
    for member in &shown {
      if let Some(parent) = member.parent {
        running_children[parent] += usize::from(
          status(member.entry) == Some(TreeStatus::Running)
            && !matches!(
              worker_state(member.entry),
              Some(WorkerRunState::Paused | WorkerRunState::Idle)
            ),
        );
      }
    }
    let mut tasks = std::collections::HashMap::new();
    for run in sources.workflows {
      if run.state != WorkflowRunState::Running {
        continue;
      }
      for task in &run.agents {
        if !task.status.is_terminal() && !task.label.trim().is_empty() {
          if let Some(id) = task.child_session_id.as_deref() {
            tasks.insert(id, (run.run_id.as_str(), task));
          }
        }
      }
    }
    let agents: Vec<_> = shown
      .iter()
      .zip(roster_lines(&shown))
      .enumerate()
      .map(|(index, (member, mut line))| {
        if let Some((run, task)) = member.entry["summary"]["sessionId"]
          .as_str()
          .and_then(|id| tasks.get(id))
        {
          let responsibility = one_line(task.label.trim());
          let assigned = std::mem::replace(&mut line.name, responsibility);
          if line.note.as_ref() == Some(&line.name) {
            line.note = None;
          }
          if assigned != line.name
            && assigned != format!("wf{run}-{}", task.ordinal)
            && member.entry["summary"]["sessionName"].as_str() == Some(&assigned)
          {
            line.note = Some(match line.note.take() {
              Some(note) => format!("{assigned}: {note}"),
              None => assigned,
            });
          }
        }
        if queued_child(member.entry) || line.status == "queued" {
          line.admission = None;
        }
        let status = status(member.entry).or_else(|| settled_status(member.entry, &line));
        let mut row = agent_row(
          member.entry,
          line,
          status,
          running_children[index],
          anchor,
          anchor_ms,
        );
        row.worker = worker_state(member.entry);
        if matches!(
          row.worker,
          Some(WorkerRunState::Paused | WorkerRunState::Idle)
        ) {
          row.activity = AgentActivity::Idle;
          row.tool = None;
          row.retry = None;
        }
        row
      })
      .collect();
    Self::with_jobs(agents, sources)
  }

  fn with_jobs(agents: Vec<AgentRow>, sources: &PanelSources<'_>) -> Self {
    let mut running_direct = 0;
    let mut running_nested = 0;
    let mut queued = 0;
    for row in &agents {
      match row.load() {
        Load::Inactive | Load::Resting => continue,
        Load::ChildQueued | Load::ProviderQueued => queued += 1,
        Load::Waiting | Load::Active | Load::Generating => {}
      }
      if row.line.depth == 1 {
        running_direct += 1;
      } else {
        running_nested += 1;
      }
    }
    let paused = sources
      .workers
      .iter()
      .filter(|worker| worker.state == WorkerRunState::Paused)
      .count();
    running_direct = running_direct.max(sources.direct_tasks.saturating_sub(paused));
    let shells = sources
      .bash
      .iter()
      .filter(|activity| activity.running())
      .map(|activity| JobRow::Bash {
        command: one_line(&activity.command),
        started_ms: activity.started_at.as_deref().and_then(wall_ms),
      });
    let runs = sources
      .workflows
      .iter()
      .filter(|run| run.state == WorkflowRunState::Running)
      .map(workflow_job);
    let session_jobs = sources.session_jobs.iter().map(|job| JobRow::Session {
      kind: job.kind,
      id: job.id.clone(),
      label: one_line(&job.label),
      started_ms: job.started_at_ms,
    });
    Self {
      agents,
      jobs: shells.chain(session_jobs).chain(runs).collect(),
      running_direct,
      running_nested,
      queued,
      pending_reports: sources.pending_reports,
    }
  }

  #[must_use]
  pub fn shown(&self, mode: PinnedAgents) -> bool {
    match mode {
      PinnedAgents::Off => false,
      PinnedAgents::Collapsed | PinnedAgents::Full => {
        !self.agents.is_empty()
          || !self.jobs.is_empty()
          || self.running_direct > 0
          || self.pending_reports > 0
      }
    }
  }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PanelSources<'a> {
  pub(crate) bash: &'a [BashActivity],
  pub(crate) workflows: &'a [WorkflowRunSnapshot],
  pub(crate) workers: &'a [SessionWorker],
  pub(crate) session_jobs: &'a [WaitingJob],
  pub(crate) direct_tasks: usize,
  pub(crate) pending_reports: usize,
}

fn workflow_job(run: &WorkflowRunSnapshot) -> JobRow {
  let counts = crate::panels::workflow_view::AgentCounts::of(&run.agents);
  JobRow::Workflow {
    name: one_line(&run.name),
    phase: run
      .phases
      .iter()
      .find(|phase| phase.state == WorkflowPhaseState::Active)
      .map(|phase| one_line(&phase.title)),
    done: if run.agents.is_empty() {
      run.done
    } else {
      counts.done
    },
    failed: if run.agents.is_empty() {
      run.failed
    } else {
      counts.failed
    },
    spawned: run.spawned,
    concurrency: run.concurrency,
    running: counts.running,
    queued: counts.queued,
    cached: counts.cached,
    cancelled: counts.cancelled,
  }
}

fn summary_flag(summary: &Value, name: &str) -> bool {
  summary.get(name).and_then(Value::as_bool) == Some(true)
}

fn queued_child(entry: &Value) -> bool {
  entry.get("queuedChild").and_then(Value::as_bool) == Some(true)
}

fn is_live(entry: &Value) -> bool {
  entry_status(entry) == AgentRosterStatus::Running || queued_child(entry)
}

fn wall_ms(iso: &str) -> Option<u64> {
  iso_to_unix_ms(iso).and_then(|ms| u64::try_from(ms).ok())
}

static CLOCK_ANCHOR: std::sync::LazyLock<(Instant, u64)> =
  std::sync::LazyLock::new(|| (Instant::now(), crate::agents::agents_view_state::now_ms()));

#[must_use]
pub(crate) fn clock_anchor() -> (Instant, u64) {
  *CLOCK_ANCHOR
}

fn instant_at(anchor: Instant, anchor_ms: u64, at_ms: u64) -> Instant {
  if at_ms <= anchor_ms {
    anchor
      .checked_sub(Duration::from_millis(anchor_ms - at_ms))
      .unwrap_or(anchor)
  } else {
    anchor + Duration::from_millis(at_ms - anchor_ms)
  }
}

fn typed<T: serde::de::DeserializeOwned>(summary: &Value, name: &str) -> Option<T> {
  summary
    .get(name)
    .and_then(|value| T::deserialize(value).ok())
}

fn settled_status(entry: &Value, line: &RosterLine) -> Option<TreeStatus> {
  match typed(&entry["summary"], "treeStatus") {
    Some(TreeStatus::Running) | None => match line.status.as_str() {
      "failed" => Some(TreeStatus::Failed),
      "done" | "finished" => Some(TreeStatus::Finished),
      "cancelled" => Some(TreeStatus::Cancelled),
      _ => None,
    },
    terminal => terminal,
  }
}

fn agent_row(
  entry: &Value,
  line: RosterLine,
  status: Option<TreeStatus>,
  running_children: usize,
  anchor: Instant,
  anchor_ms: u64,
) -> AgentRow {
  let summary = &entry["summary"];
  let time = |value: Option<&Value>| value.and_then(Value::as_str).and_then(wall_ms);
  let created_ms = time(summary.get("created"));
  let settled = AgentRow {
    line,
    status: status.unwrap_or(TreeStatus::Running),
    role: typed(summary, "treeRole"),
    scope: typed(summary, "treeScope").unwrap_or_default(),
    elapsed_secs: None,
    activity: AgentActivity::Idle,
    tool: None,
    retry: None,
    context: None,
    cost: summary
      .get("usage")
      .and_then(|usage| usage.get("cost"))
      .and_then(Value::as_f64),
    heard_ms: None,
    worker: None,
  };
  match status {
    None => settled,
    Some(TreeStatus::Finished | TreeStatus::Failed | TreeStatus::Cancelled) => {
      let ended_ms = time(summary.get("lastActivityAt")).or_else(|| time(summary.get("modified")));
      AgentRow {
        elapsed_secs: created_ms
          .zip(ended_ms)
          .map(|(start, end)| end.saturating_sub(start) / 1_000),
        ..settled
      }
    }
    Some(TreeStatus::Running) => {
      let current: Option<CurrentTool> = typed(summary, "currentTool");
      let retry: Option<RetryWait> = typed(summary, "retry");
      let park: Option<QuotaPark> = typed(summary, "quotaPark");
      let waiting: Option<crate::status::activity::WaitingOn> = typed(summary, "waitingOn");
      let tool = current.map(|tool| ToolRun {
        started_ms: tool.started_at.as_deref().and_then(wall_ms),
        name: tool.name,
      });
      let heard_ms = [
        time(entry.get("lastHeardFromAt")),
        time(summary.get("lastActivityAt")),
        tool.as_ref().and_then(|tool| tool.started_ms),
        created_ms,
      ]
      .into_iter()
      .flatten()
      .max();
      let between_turns =
        !summary_flag(summary, "isStreaming") && !summary_flag(summary, "isCompacting");
      let activity = match (park, waiting) {
        (Some(park), _) => AgentActivity::Parked(park),
        (None, Some(waiting)) if between_turns => AgentActivity::Waiting(waiting),
        (None, _) if summary_flag(summary, "hasRunningSubagents") && between_turns => {
          AgentActivity::Background {
            tasks: running_children.max(1),
          }
        }
        (None, _) => AgentActivity::Working {
          phase: phase(entry, &settled.line, retry.is_some(), tool.is_some()),
          since: created_ms.map_or(anchor, |created| instant_at(anchor, anchor_ms, created)),
        },
      };
      AgentRow {
        activity,
        tool,
        retry,
        context: summary
          .get("contextUsage")
          .and_then(ContextUsage::from_wire),
        heard_ms,
        ..settled
      }
    }
  }
}

fn phase(entry: &Value, line: &RosterLine, retrying: bool, tool_running: bool) -> TurnPhase {
  let summary = &entry["summary"];
  let worker_state = summary.get("workerState").and_then(Value::as_str);
  if line.status == "queued" || queued_child(entry) {
    TurnPhase::Queued
  } else if line.status == "recovering" || worker_state.is_some_and(|state| state != "ready") {
    TurnPhase::Reconnecting
  } else if retrying {
    TurnPhase::Retrying
  } else if summary_flag(summary, "isCompacting") {
    TurnPhase::Compacting
  } else if line.admission == Some(ModelAdmission::Queued) {
    TurnPhase::Queued
  } else if tool_running
    || summary_flag(summary, "isRunningTools")
    || summary_flag(summary, "isBashRunning")
  {
    TurnPhase::RunningTool
  } else if line.admission == Some(ModelAdmission::Generating)
    || summary_flag(summary, "isStreaming")
  {
    TurnPhase::Thinking
  } else {
    TurnPhase::Requesting
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Load {
  Active,
  Waiting,
  ChildQueued,
  ProviderQueued,
  Generating,
  Inactive,
  Resting,
}

impl AgentRow {
  fn load(&self) -> Load {
    match self.activity {
      AgentActivity::Idle
        if self.status == TreeStatus::Running
          && self.worker.is_none()
          && self.line.status != "idle" =>
      {
        Load::Inactive
      }
      AgentActivity::Idle => Load::Resting,
      AgentActivity::Working {
        phase: TurnPhase::Queued,
        ..
      } if self.line.admission == Some(ModelAdmission::Queued) => Load::ProviderQueued,
      AgentActivity::Working {
        phase: TurnPhase::Queued,
        ..
      } => Load::ChildQueued,
      AgentActivity::Working {
        phase: TurnPhase::Thinking,
        ..
      } if self.line.admission == Some(ModelAdmission::Generating) => Load::Generating,
      AgentActivity::Waiting(_)
      | AgentActivity::Parked(_)
      | AgentActivity::Background { .. }
      | AgentActivity::Working {
        phase: TurnPhase::Requesting | TurnPhase::Reconnecting | TurnPhase::Retrying,
        ..
      } => Load::Waiting,
      AgentActivity::Working { .. } => Load::Active,
    }
  }

  fn indicator_text(&self, view: &PanelView<'_>, load: Load) -> Option<String> {
    let label = match load {
      Load::Generating => "Generating",
      Load::ProviderQueued => "Provider queued",
      Load::ChildQueued => "Child queued",
      Load::Active | Load::Resting | Load::Inactive | Load::Waiting => {
        return self
          .activity
          .indicator(view.now, view.now_ms)
          .map(|indicator| indicator.text);
      }
    };
    let AgentActivity::Working { since, .. } = self.activity else {
      return None;
    };
    let elapsed = format_working_elapsed(view.now.saturating_duration_since(since).as_secs());
    Some(format!("{label}{SEP}{elapsed}"))
  }

  #[must_use]
  pub fn quiet_secs(&self, stuck_after_secs: u64, now_ms: u64) -> Option<u64> {
    match &self.activity {
      AgentActivity::Working { phase, .. } => {
        if stuck_after_secs == 0 || *phase == TurnPhase::Retrying {
          return None;
        }
        let quiet = now_ms.saturating_sub(self.heard_ms?) / 1_000;
        (quiet >= stuck_after_secs).then_some(quiet)
      }
      AgentActivity::Parked(_)
      | AgentActivity::Waiting(_)
      | AgentActivity::Background { .. }
      | AgentActivity::Idle => None,
    }
  }
}

pub(crate) fn render_agents_panel(
  panel: &AgentsPanel,
  view: &PanelView<'_>,
  theme: &Theme,
  width: usize,
) -> Vec<Line> {
  if width == 0 || !panel.shown(view.mode) {
    return Vec::new();
  }
  let total = panel.agents.len() + panel.jobs.len();
  let visible = match view.mode {
    PinnedAgents::Collapsed => total.min(COLLAPSED_ROWS),
    PinnedAgents::Off | PinnedAgents::Full => total,
  };
  let hidden = total - visible;
  let agent_slots = panel
    .agents
    .len()
    .min(visible.saturating_sub(usize::from(!panel.jobs.is_empty())));
  let mut rows = vec![title_line(panel, view, theme)];
  let preview = hidden > 0;
  let resting = |row: &&AgentRow| preview && row.activity == AgentActivity::Idle;
  let agents = panel.agents.iter();
  rows.extend(
    agents
      .clone()
      .filter(|row| !resting(row))
      .chain(agents.filter(resting))
      .take(agent_slots)
      .map(|row| agent_line(row, view, theme, width)),
  );
  let workflow = |job: &&JobRow| preview && matches!(job, JobRow::Workflow { .. });
  let jobs = panel.jobs.iter();
  rows.extend(
    jobs
      .clone()
      .filter(workflow)
      .chain(jobs.filter(|job| !workflow(job)))
      .take(visible - agent_slots)
      .map(|job| job_line(job, view, theme, width)),
  );
  if hidden > 0 {
    let keys = match view.expand_reach {
      ExpandReach::Focused => format!(" ({}: expand)", view.expand_key),
      ExpandReach::AfterFocus(focus_key) => {
        format!(" ({focus_key}, {}: expand)", view.expand_key)
      }
      ExpandReach::Blocked => String::new(),
    };
    rows.push(vec![Span::styled(
      format!("   {ELLIPSIS} {hidden} more{keys}"),
      theme.fg_style(ThemeColor::Muted),
    )]);
  }
  let ellipsis = &ELLIPSIS[..width.min(ELLIPSIS.len())];
  rows
    .iter()
    .map(|row| truncate_line(row, width, ellipsis))
    .collect()
}

fn title_line(panel: &AgentsPanel, view: &PanelView<'_>, theme: &Theme) -> Line {
  let (mut quiet, mut paused, mut idle, mut settled, mut waiting, mut working) = (0, 0, 0, 0, 0, 0);
  let (mut child_queued, mut provider_queued, mut generating, mut inactive) = (0, 0, 0, 0);
  for row in &panel.agents {
    quiet += usize::from(row.quiet_secs(view.stuck_after_secs, view.now_ms).is_some());
    if row.status != TreeStatus::Running {
      settled += 1;
      continue;
    }
    match row.load() {
      Load::Active => working += 1,
      Load::Waiting => waiting += 1,
      Load::Resting if row.worker == Some(WorkerRunState::Paused) => paused += 1,
      Load::Inactive => inactive += 1,
      Load::Resting => idle += 1,
      Load::ChildQueued => child_queued += 1,
      Load::ProviderQueued => provider_queued += 1,
      Load::Generating => generating += 1,
    }
  }
  let resting: Vec<String> = [
    (paused, "paused"),
    (idle, "idle"),
    (inactive, "inactive"),
    (settled, "settled"),
  ]
  .into_iter()
  .filter(|(count, _)| *count > 0)
  .map(|(count, state)| format!("{count} {state}"))
  .collect();
  let plural = crate::transcript::memory_block::plural;
  let active = panel.running_direct + panel.running_nested;
  let resting_text = (!resting.is_empty()).then(|| resting.join(", "));
  let mut head = (active > 0).then(|| plural(active as u64, "agent", "agents"));
  let mut tail = String::new();
  if let Some(resting) = resting_text {
    if head.is_some() {
      tail.push_str(" (");
      tail.push_str(&resting);
      tail.push(')');
    } else {
      head = Some(resting);
    }
  }
  let jobs = (!panel.jobs.is_empty()).then(|| plural(panel.jobs.len() as u64, "job", "jobs"));
  let reports = (panel.pending_reports > 0).then(|| {
    format!(
      "{} pending",
      plural(panel.pending_reports as u64, "report", "reports")
    )
  });
  for label in [jobs, reports].into_iter().flatten() {
    if head.is_none() {
      head = Some(label);
    } else {
      tail.push_str(", ");
      tail.push_str(&label);
    }
  }
  let title = theme
    .fg_style(ThemeColor::Accent)
    .add_modifier(Modifier::BOLD);
  let mut line = vec![Span::raw(" ")];
  if panel
    .jobs
    .iter()
    .any(|job| matches!(job, JobRow::Workflow { .. }))
  {
    line.push(Span::styled("Swarm  ", title));
  }
  if let Some(head) = head {
    line.push(Span::styled(
      head,
      if view.focused {
        title.add_modifier(Modifier::REVERSED)
      } else {
        title
      },
    ));
    if !tail.is_empty() {
      line.push(Span::styled(tail, theme.fg_style(ThemeColor::Muted)));
    }
  }
  if quiet > 0 {
    line.push(Span::styled(
      format!("  {WARN} {quiet} quiet"),
      theme.fg_style(ThemeColor::Warning),
    ));
  }
  if working + waiting + panel.queued + generating > 0 {
    for (count, label, color) in [
      (working, "active", ThemeColor::Muted),
      (generating, "generating", ThemeColor::Muted),
      (waiting, "waiting", ThemeColor::Warning),
      (child_queued, "queued", ThemeColor::Warning),
      (provider_queued, "provider queued", ThemeColor::Warning),
    ] {
      if count > 0 {
        line.push(Span::styled(
          format!("  {count} {label}"),
          theme.fg_style(color),
        ));
      }
    }
  }
  if panel.running_nested > 0 {
    line.push(Span::styled(
      format!(
        "  {} direct, {} nested",
        panel.running_direct, panel.running_nested
      ),
      theme.fg_style(ThemeColor::Muted),
    ));
  }
  if view.focused {
    line.push(Span::styled(
      format!(
        "  {}: agents view - {}: expand",
        view.open_key, view.expand_key
      ),
      theme.fg_style(ThemeColor::Dim),
    ));
  }
  line
}

fn role_label(role: TreeRole) -> &'static str {
  match role {
    TreeRole::Root => "root",
    TreeRole::Left => "L",
    TreeRole::Right => "R",
    TreeRole::Help => "help",
    TreeRole::Integrator => "integrator",
  }
}

fn scope_text(scope: &[String], cols: usize) -> String {
  let paths: Vec<&str> = scope
    .iter()
    .map(|path| if path.is_empty() { "." } else { path.as_str() })
    .collect();
  let rest = |taken: usize| match paths.len() - taken {
    0 => String::new(),
    more => format!(" +{more}"),
  };
  let fitting = (1..=paths.len()).rev().find_map(|taken| {
    let text = format!("{}{}", paths[..taken].join(" "), rest(taken));
    (str_width(&text) <= cols).then_some(text)
  });
  fitting.unwrap_or_else(|| {
    let more = rest(1);
    let room = cols.saturating_sub(str_width(ELLIPSIS) + str_width(&more));
    let mut used = 0;
    let mut tail: Vec<char> = paths[0]
      .chars()
      .rev()
      .take_while(|c| {
        used += char_width(*c);
        used <= room
      })
      .collect();
    tail.reverse();
    format!("{ELLIPSIS}{}{more}", tail.into_iter().collect::<String>())
  })
}

fn since_secs(start_ms: u64, now_ms: u64) -> u64 {
  now_ms.saturating_sub(start_ms) / 1_000
}

fn agent_line(row: &AgentRow, view: &PanelView<'_>, theme: &Theme, width: usize) -> Line {
  let muted = theme.fg_style(ThemeColor::Muted);
  let dim = theme.fg_style(ThemeColor::Dim);
  let warning = theme.fg_style(ThemeColor::Warning);
  let quiet = row.quiet_secs(view.stuck_after_secs, view.now_ms);
  let load = row.load();
  let active = matches!(load, Load::Active | Load::Generating);
  let (icon, outcome) = match row.status {
    TreeStatus::Finished => (
      Span::styled(OK, theme.fg_style(ThemeColor::Success)),
      Some("finished"),
    ),
    TreeStatus::Failed => (
      Span::styled(FAIL, theme.fg_style(ThemeColor::Error)),
      Some("failed"),
    ),
    TreeStatus::Cancelled => (Span::styled(DOT_OFF, muted), Some("cancelled")),
    TreeStatus::Running if load == Load::Inactive => {
      (Span::styled(DOT_OFF, muted), Some("inactive"))
    }
    TreeStatus::Running if load == Load::Resting && row.worker.is_none() => {
      (Span::styled(DOT_OFF, muted), Some("idle"))
    }
    TreeStatus::Running => {
      let icon = match (quiet, active) {
        (Some(_), _) => Span::styled(WARN, warning),
        (None, true) => Span::styled(
          working_icon_frame(view.frame),
          theme.fg_style(ThemeColor::Success),
        ),
        (None, false) => Span::styled(DOT_HALF, warning),
      };
      (icon, None)
    }
  };
  let mut line = vec![
    Span::raw(" "),
    icon,
    Span::raw(" "),
    Span::styled(truncate_middle(&row.line.tree, width / 5, ELLIPSIS), dim),
    Span::styled(
      truncate_middle(&row.line.name, width / 3, ELLIPSIS),
      theme.fg_style(ThemeColor::Accent),
    ),
  ];
  let identity = line.len();
  match row.worker {
    Some(WorkerRunState::Paused) => line.push(Span::styled("  paused", warning)),
    Some(WorkerRunState::Idle) => line.push(Span::styled("  idle", muted)),
    Some(
      WorkerRunState::Running
      | WorkerRunState::Finished
      | WorkerRunState::Failed
      | WorkerRunState::Cancelled
      | WorkerRunState::Stopped,
    )
    | None => {}
  }
  if let Some(text) = row
    .indicator_text(view, load)
    .filter(|_| !(active && row.tool.is_some() && width < 80))
  {
    line.push(Span::styled(
      format!("  {text}"),
      theme.fg_style(ThemeColor::Text),
    ));
  }
  if let Some(outcome) = outcome {
    let elapsed = row.elapsed_secs.map_or_else(String::new, |secs| {
      format!(" {}", format_working_elapsed(secs))
    });
    line.push(Span::styled(format!("  {outcome}{elapsed}"), muted));
  }
  if let Some(tool) = &row.tool {
    let elapsed = tool.started_ms.map(|start| since_secs(start, view.now_ms));
    line.push(Span::styled(format!("  {ARROW} {}", tool.name), muted));
    if let Some(elapsed) = elapsed {
      line.push(Span::styled(
        format!(" {}", format_working_elapsed(elapsed)),
        if elapsed >= SLOW_TOOL_SECS {
          warning
        } else {
          muted
        },
      ));
    }
  }
  if let Some(retry) = &row.retry {
    let attempts = if let Some(max) = retry.max_attempts {
      format!("{}/{max}", retry.attempt)
    } else {
      retry.attempt.to_string()
    };
    let wait = wall_ms(&retry.retry_at).map_or_else(String::new, |at| {
      format!(" in {}s", at.saturating_sub(view.now_ms).div_ceil(1_000))
    });
    line.push(Span::styled(
      format!("  retry {attempts}{wait}: {}", retry.error),
      warning,
    ));
  }
  if let Some(quiet) = quiet {
    line.push(Span::styled(
      format!("  no activity for {}", format_working_elapsed(quiet)),
      warning,
    ));
  }
  if let Some(note) = &row.line.note {
    line.push(Span::styled(
      format!("  {note}"),
      theme.fg_style(ThemeColor::Text),
    ));
  }
  if line_width(&line) + str_width(ELLIPSIS) + 2 >= width {
    return line;
  }
  let activity_end = line.len();
  if let Some(context) = row.context {
    let percent = context.percent();
    line.push(Span::styled(
      format!(
        "  ctx {}/{} {percent:.0}%",
        format_token_count(context.tokens),
        format_token_count(context.context_window)
      ),
      if percent >= CONTEXT_WARN_PERCENT {
        warning
      } else {
        dim
      },
    ));
  }
  if let Some(cost) = row.cost.filter(|cost| *cost > 0.0) {
    line.push(Span::styled(format!("  ${cost:.2}"), dim));
  }
  let mut details = Line::new();
  if let Some(role) = row.role {
    details.push(Span::styled(format!("  {}", role_label(role)), muted));
  }
  if !row.scope.is_empty() {
    details.push(Span::styled(
      format!("  {}", scope_text(&row.scope, SCOPE_COLS)),
      dim,
    ));
  }
  if row.line.model != "-" || row.role.is_some() {
    details.push(Span::styled(format!("  {}", row.line.model), muted));
  }
  let at = if line_width(&line) + line_width(&details) <= width {
    identity
  } else {
    activity_end
  };
  line.splice(at..at, details);
  line
}

fn job_line(job: &JobRow, view: &PanelView<'_>, theme: &Theme, width: usize) -> Line {
  let muted = theme.fg_style(ThemeColor::Muted);
  let push_elapsed = |line: &mut Line, started_ms: &Option<u64>| {
    if let Some(start) = started_ms {
      line.push(Span::styled(
        format!(
          "  {}",
          format_working_elapsed(since_secs(*start, view.now_ms))
        ),
        muted,
      ));
    }
  };
  let mut line = vec![
    Span::raw(" "),
    Span::styled(
      working_icon_frame(view.frame),
      theme.fg_style(ThemeColor::Success),
    ),
    Span::raw(" "),
  ];
  match job {
    JobRow::Bash {
      command,
      started_ms,
    } => {
      line.push(Span::styled(
        format!("$ {command}"),
        theme.fg_style(ThemeColor::BashMode),
      ));
      push_elapsed(&mut line, started_ms);
    }
    JobRow::Workflow {
      name,
      phase,
      done,
      failed,
      spawned,
      running,
      queued,
      cached,
      cancelled,
      concurrency,
    } => {
      let name = truncate_middle(name, width / 4, ELLIPSIS);
      line.push(Span::styled(
        format!("workflow {name}"),
        theme.fg_style(ThemeColor::Accent),
      ));
      line.push(Span::styled(
        format!("  {running}/{concurrency} running"),
        muted,
      ));
      for (count, label, tone) in [
        (*queued, "queued", ThemeColor::Warning),
        (*failed, "failed", ThemeColor::Error),
        (*cancelled, "cancelled", ThemeColor::Warning),
        (*cached, "cached", ThemeColor::Muted),
      ] {
        if count > 0 {
          line.push(Span::styled(
            format!(", {count} {label}"),
            theme.fg_style(tone),
          ));
        }
      }
      if *spawned > 0 {
        line.push(Span::styled(format!("  {done}/{spawned} done"), muted));
      }
      if let Some(phase) = phase {
        line.push(Span::styled(format!("  {phase}"), muted));
      }
      line.push(Span::styled(
        "  /workflows",
        theme.fg_style(ThemeColor::Dim),
      ));
    }
    JobRow::Session {
      kind,
      id,
      label,
      started_ms,
    } => {
      let (name, color) = match kind {
        WaitingJobKind::Cell => ("cell", ThemeColor::Accent),
        WaitingJobKind::Shell => ("shell", ThemeColor::BashMode),
        WaitingJobKind::Unknown => ("job", ThemeColor::Accent),
      };
      let id = truncate_middle(id.as_str(), width / 3, ELLIPSIS);
      line.push(Span::styled(format!("{name} {id}"), theme.fg_style(color)));
      if !label.is_empty() {
        line.push(Span::styled(format!("  {label}"), muted));
      }
      push_elapsed(&mut line, started_ms);
    }
  }
  line
}

#[cfg(test)]
mod tests;
