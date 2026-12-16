//! The pinned agents block: above the composer, the session's agent
//! trees, one row per node drawn with tree connectors, and one row per
//! running job (a kernel shell, a workflow run); visible while anything
//! runs and gone when nothing does. A tree shows whole while any of its
//! nodes runs: its settled nodes stay with their outcome.
//!
//! A node row names, from its pushed roster row only: its status (the
//! [`AgentActivity`] indicator while it runs: the phase and how long it
//! runs; finished, failed or cancelled and its run time once settled),
//! its role in the tree (root, L, R, help, integrator), its scope, its
//! model and reasoning level, the tool it runs and for how long, a retry
//! wait, its context use, its spend, and a quiet signal when nothing was
//! heard from it for `terminal.stuckAfterSecs`. The block renders from
//! state already in memory: a frame never waits on the daemon.

use std::time::{Duration, Instant};

use serde_json::Value;

use eukhe_types::daemon::agent_roster::{summary_admission, AgentRosterStatus, ModelAdmission};
use eukhe_types::daemon::agent_tree::{TreeRole, TreeStatus};
use eukhe_types::daemon::{
    CurrentTool, RetryWait, SessionWorker, WaitingJob, WaitingJobKind, WorkerRunState,
};
use eukhe_types::job::JobId;
use eukhe_types::workflow::{WorkflowPhaseState, WorkflowRunSnapshot, WorkflowRunState};

use crate::activity::{AgentActivity, QuotaPark, TurnPhase};
use crate::agents_view_state::iso_to_unix_ms;
use crate::bash_view::BashActivity;
use crate::chat::{format_working_elapsed, working_icon_frame};
use crate::chrome::{format_token_count, ContextUsage};
use crate::glyphs::{ARROW, DOT_HALF, DOT_OFF, ELLIPSIS, FAIL, OK, WARN};
use crate::style::Modifier;
use crate::subagents::{entry_status, SessionIdentity};
use crate::swarm_block::{family_members, live_trees, roster_lines, status_label, RosterLine};
use crate::theme::{Theme, ThemeColor};
use crate::width::{char_width, str_width, truncate_line};
use crate::{Line, Span};

/// `terminal.stuckAfterSecs`'s default.
pub const DEFAULT_STUCK_AFTER_SECS: u64 = 60;

/// Rows the collapsed block shows before its `... N more` row.
pub const COLLAPSED_ROWS: usize = 3;

/// A tool call running longer than this shows its elapsed time in the
/// warning color.
pub const SLOW_TOOL_SECS: u64 = 5;

/// A context use at or past this percent shows in the warning color.
const CONTEXT_WARN_PERCENT: f64 = 90.0;

/// Columns a node's scope takes at most.
pub const SCOPE_COLS: usize = 32;

/// How the block shows (`terminal.pinnedAgents`, omp
/// `display.pinnedAgents`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PinnedAgents {
    /// No block.
    Off,
    /// The first [`COLLAPSED_ROWS`] rows and a count of the rest.
    #[default]
    Collapsed,
    /// Every row.
    Full,
}

impl PinnedAgents {
    /// The setting's value; anything else reads as the default.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        match text {
            "off" => Self::Off,
            "full" => Self::Full,
            _ => Self::Collapsed,
        }
    }

    /// The expand key: a collapsed block opens in full, a full one (or
    /// one the setting turned off) folds to collapsed.
    #[must_use]
    pub fn toggled(self) -> Self {
        match self {
            Self::Collapsed => Self::Full,
            Self::Full | Self::Off => Self::Collapsed,
        }
    }
}

/// A tool call an agent runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRun {
    pub name: String,
    /// When it started (Unix ms); unknown for a call a restarted worker
    /// found running.
    pub started_ms: Option<u64>,
}

/// One node of an agent tree (or a subagent outside a tree).
#[derive(Debug, Clone, PartialEq)]
pub struct AgentRow {
    /// The family row: tree connectors, name, status, admission, depth,
    /// model with its reasoning level, and note.
    pub line: RosterLine,
    /// Running, or how the node's last run ended.
    pub status: TreeStatus,
    /// The node's role in its tree (`summary.treeRole`).
    pub role: Option<TreeRole>,
    /// The paths the node owns (`summary.treeScope`; `""`: everything).
    pub scope: Vec<String>,
    /// A settled node's run time: its creation to its last activity.
    pub elapsed_secs: Option<u64>,
    /// What the agent does; a working agent counts from its creation.
    pub activity: AgentActivity,
    pub tool: Option<ToolRun>,
    pub retry: Option<RetryWait>,
    pub context: Option<ContextUsage>,
    /// Its own spend (USD).
    pub cost: Option<f64>,
    /// The last word from the agent (Unix ms): the supervisor's last
    /// delta, its newest message, its tool's start, or its creation.
    pub heard_ms: Option<u64>,
    /// The main session's worker's state (`summary.workers` of main's
    /// row): a worker stays listed while paused or idle, and says so.
    pub worker: Option<WorkerRunState>,
}

/// One running job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobRow {
    /// A kernel shell.
    Bash {
        command: String,
        started_ms: Option<u64>,
    },
    /// A session job of the agent's own work (a detached `python` cell,
    /// a detached `bash` tool script), from the session's `waitingOn`.
    Session {
        kind: WaitingJobKind,
        id: JobId,
        label: String,
        started_ms: Option<u64>,
    },
    /// A dynamic workflow run.
    Workflow {
        name: String,
        /// The active phase's title.
        phase: Option<String>,
        done: u32,
        failed: u32,
        spawned: u32,
    },
}

/// The block's content: the nodes of the shown agent trees in tree
/// order, then the running jobs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AgentsPanel {
    pub agents: Vec<AgentRow>,
    pub jobs: Vec<JobRow>,
}

/// How the expand key reaches the block from where the keys go now: the
/// "N more" row names only keys that work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExpandReach<'a> {
    /// The dock holds the focus: the expand key toggles the block.
    Focused,
    /// The editor holds the keys (a space there is text): this key hands
    /// the focus to the dock first.
    AfterFocus(&'a str),
    /// The dock refuses the focus now (the armed exit hint, or the
    /// streaming follow-up hint over a draft): no key expands the block.
    Blocked,
}

/// What a render of the block needs besides its content.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PanelView<'a> {
    pub(crate) mode: PinnedAgents,
    /// `terminal.stuckAfterSecs`; `0` turns the quiet signal off.
    pub(crate) stuck_after_secs: u64,
    /// The dock's focus rests on the subagents group: the title shows the
    /// keys.
    pub(crate) focused: bool,
    /// The key that opens the agents view.
    pub(crate) open_key: &'a str,
    /// The key that expands or collapses the block.
    pub(crate) expand_key: &'a str,
    /// How the expand key reaches the block now.
    pub(crate) expand_reach: ExpandReach<'a>,
    pub(crate) frame: usize,
    pub(crate) now: Instant,
    pub(crate) now_ms: u64,
}

impl AgentsPanel {
    /// The block of the session `root` from the roster, the session's
    /// shells, its workflow runs, and its workers (they stay listed while
    /// paused or idle): every tree of the session's family with a live
    /// node, whole. `anchor` and `anchor_ms` name one instant on the
    /// monotonic and the wall clock ([`clock_anchor`]): an agent's
    /// creation time maps through them onto the monotonic clock its
    /// indicator counts on.
    #[must_use]
    pub(crate) fn build(
        roster: &[Value],
        root: &SessionIdentity,
        sources: &PanelSources<'_>,
        anchor: Instant,
        anchor_ms: u64,
    ) -> Self {
        let worker_state = |entry: &Value| {
            let id = entry["summary"]
                .get("activeSessionId")
                .and_then(Value::as_str)?;
            sources
                .workers
                .iter()
                .find(|worker| {
                    worker.active_session_id == id && worker.state != WorkerRunState::Stopped
                })
                .map(|worker| worker.state)
        };
        let listed = |entry: &Value| is_live(entry) || worker_state(entry).is_some();
        let family = family_members(roster, root);
        let shown = live_trees(&family, |member| listed(member.entry));
        let agents = shown
            .iter()
            .zip(roster_lines(&shown))
            .enumerate()
            .map(|(index, (member, line))| {
                let running_children = shown
                    .iter()
                    .filter(|other| other.parent == Some(index) && is_live(other.entry))
                    .count();
                let status = if listed(member.entry) {
                    TreeStatus::Running
                } else {
                    settled_status(member.entry)
                };
                let mut row = agent_row(
                    member.entry,
                    line,
                    status,
                    running_children,
                    anchor,
                    anchor_ms,
                );
                row.worker = worker_state(member.entry);
                if matches!(
                    row.worker,
                    Some(WorkerRunState::Paused | WorkerRunState::Idle)
                ) {
                    row.activity = AgentActivity::Idle;
                }
                row
            })
            .collect();
        let shells = sources
            .bash
            .iter()
            .filter(|activity| activity.running())
            .map(|activity| JobRow::Bash {
                command: activity.command.clone(),
                started_ms: activity.started_at.as_deref().and_then(wall_ms),
            });
        let runs = sources
            .workflows
            .iter()
            .filter(|run| run.state == WorkflowRunState::Running)
            .map(|run| JobRow::Workflow {
                name: run.name.clone(),
                phase: run
                    .phases
                    .iter()
                    .find(|phase| phase.state == WorkflowPhaseState::Active)
                    .map(|phase| phase.title.clone()),
                done: run.done,
                failed: run.failed,
                spawned: run.spawned,
            });
        let session_jobs = sources.session_jobs.iter().map(|job| JobRow::Session {
            kind: job.kind,
            id: job.id.clone(),
            label: job.label.clone(),
            started_ms: job.started_at_ms,
        });
        Self {
            agents,
            jobs: shells.chain(session_jobs).chain(runs).collect(),
        }
    }

    /// Whether the block shows: the setting leaves it on and something
    /// runs.
    #[must_use]
    pub fn shown(&self, mode: PinnedAgents) -> bool {
        match mode {
            PinnedAgents::Off => false,
            PinnedAgents::Collapsed | PinnedAgents::Full => {
                !self.agents.is_empty() || !self.jobs.is_empty()
            }
        }
    }
}

/// The session's other feeds the block reads besides the roster.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PanelSources<'a> {
    pub(crate) bash: &'a [BashActivity],
    pub(crate) workflows: &'a [WorkflowRunSnapshot],
    /// Main's workers (`summary.workers` of its roster row).
    pub(crate) workers: &'a [SessionWorker],
    /// The session's running jobs (its summary's `waitingOn`): detached
    /// cells and `bash` tool scripts, apart from the kernel shells above.
    pub(crate) session_jobs: &'a [WaitingJob],
}

/// A summary flag read as its wire boolean (`Some(true)` only).
fn summary_flag(summary: &Value, name: &str) -> bool {
    summary.get(name).and_then(Value::as_bool) == Some(true)
}

/// A child run admitted but not started.
fn queued_child(entry: &Value) -> bool {
    entry.get("queuedChild").and_then(Value::as_bool) == Some(true)
}

/// A running family member, or a child run admitted but not started.
fn is_live(entry: &Value) -> bool {
    entry_status(entry) == AgentRosterStatus::Running || queued_child(entry)
}

/// An RFC 3339 time as Unix ms.
fn wall_ms(iso: &str) -> Option<u64> {
    iso_to_unix_ms(iso).and_then(|ms| u64::try_from(ms).ok())
}

/// One instant on the monotonic clock and the wall clock, taken once per
/// process: the anchor every [`AgentsPanel::build`] maps wall times
/// through.
static CLOCK_ANCHOR: std::sync::LazyLock<(Instant, u64)> =
    std::sync::LazyLock::new(|| (Instant::now(), crate::agents_view_state::now_ms()));

/// The process's [`CLOCK_ANCHOR`].
#[must_use]
pub(crate) fn clock_anchor() -> (Instant, u64) {
    *CLOCK_ANCHOR
}

/// The monotonic instant of the wall time `at_ms`, through the anchor.
fn instant_at(anchor: Instant, anchor_ms: u64, at_ms: u64) -> Instant {
    if at_ms <= anchor_ms {
        anchor
            .checked_sub(Duration::from_millis(anchor_ms - at_ms))
            .unwrap_or(anchor)
    } else {
        anchor + Duration::from_millis(at_ms - anchor_ms)
    }
}

/// One summary field read as its wire type.
fn typed<T: serde::de::DeserializeOwned>(summary: &Value, name: &str) -> Option<T> {
    summary
        .get(name)
        .and_then(|value| T::deserialize(value).ok())
}

/// How a settled node's last run ended (`summary.treeStatus`); a member
/// outside the tree reads its task state.
fn settled_status(entry: &Value) -> TreeStatus {
    match typed(&entry["summary"], "treeStatus") {
        // Its session stopped with the run in flight.
        Some(TreeStatus::Running) => TreeStatus::Cancelled,
        Some(status) => status,
        None if status_label(entry) == "failed" => TreeStatus::Failed,
        None => TreeStatus::Finished,
    }
}

fn agent_row(
    entry: &Value,
    line: RosterLine,
    status: TreeStatus,
    running_children: usize,
    anchor: Instant,
    anchor_ms: u64,
) -> AgentRow {
    let summary = &entry["summary"];
    let time = |value: Option<&Value>| value.and_then(Value::as_str).and_then(wall_ms);
    let created_ms = time(summary.get("created"));
    let settled = AgentRow {
        line,
        status,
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
        TreeStatus::Finished | TreeStatus::Failed | TreeStatus::Cancelled => {
            let ended_ms =
                time(summary.get("lastActivityAt")).or_else(|| time(summary.get("modified")));
            AgentRow {
                elapsed_secs: created_ms
                    .zip(ended_ms)
                    .map(|(start, end)| end.saturating_sub(start) / 1_000),
                ..settled
            }
        }
        TreeStatus::Running => {
            let current: Option<CurrentTool> = typed(summary, "currentTool");
            let retry: Option<RetryWait> = typed(summary, "retry");
            let park: Option<QuotaPark> = typed(summary, "quotaPark");
            let waiting: Option<crate::activity::WaitingOn> = typed(summary, "waitingOn");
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
                    phase: phase(entry, retry.is_some(), tool.is_some()),
                    since: created_ms
                        .map_or(anchor, |created| instant_at(anchor, anchor_ms, created)),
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

/// The turn phase a running agent's row reads as.
fn phase(entry: &Value, retrying: bool, tool_running: bool) -> TurnPhase {
    let summary = &entry["summary"];
    let label = entry.get("statusLabel").and_then(Value::as_str);
    let worker_state = summary.get("workerState").and_then(Value::as_str);
    if label == Some("queued") || queued_child(entry) {
        TurnPhase::Queued
    } else if label == Some("recovering") || worker_state.is_some_and(|state| state != "ready") {
        TurnPhase::Reconnecting
    } else if retrying {
        TurnPhase::Retrying
    } else if summary_flag(summary, "isCompacting") {
        TurnPhase::Compacting
    } else if summary_admission(summary) == Some(ModelAdmission::Queued) {
        TurnPhase::Queued
    } else if tool_running
        || summary_flag(summary, "isRunningTools")
        || summary_flag(summary, "isBashRunning")
    {
        TurnPhase::RunningTool
    } else if summary_flag(summary, "isStreaming") {
        TurnPhase::Thinking
    } else {
        TurnPhase::Requesting
    }
}

impl AgentRow {
    /// Seconds since the last word from a working agent, once that reaches
    /// `stuck_after_secs` (`0` turns the signal off). A retry wait, a
    /// park, and background work wait on purpose and never read as quiet.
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

/// The block's rows: a title, then one row per agent and job (the first
/// [`COLLAPSED_ROWS`] and a `... N more` row while collapsed). Empty while
/// [`AgentsPanel::shown`] is false.
pub(crate) fn render_agents_panel(
    panel: &AgentsPanel,
    view: &PanelView<'_>,
    theme: &Theme,
    width: usize,
) -> Vec<Line> {
    if !panel.shown(view.mode) {
        return Vec::new();
    }
    let mut rows: Vec<Line> = panel
        .agents
        .iter()
        .map(|row| agent_line(row, view, theme))
        .chain(panel.jobs.iter().map(|job| job_line(job, view, theme)))
        .collect();
    let total = rows.len();
    let visible = match view.mode {
        PinnedAgents::Collapsed => total.min(COLLAPSED_ROWS),
        PinnedAgents::Off | PinnedAgents::Full => total,
    };
    let hidden = total - visible;
    rows.truncate(visible);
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
    let mut out = vec![title_line(panel, view, theme)];
    out.extend(rows);
    out.iter()
        .map(|row| truncate_line(row, width, ELLIPSIS))
        .collect()
}

/// `agents 2 (1 settled), jobs 1` (the agents part bold, the focus
/// anchor), the paused, idle and settled agents, the quiet count in the
/// warning color, and the keys while focused.
fn title_line(panel: &AgentsPanel, view: &PanelView<'_>, theme: &Theme) -> Line {
    let quiet = panel
        .agents
        .iter()
        .filter(|row| row.quiet_secs(view.stuck_after_secs, view.now_ms).is_some())
        .count();
    let in_state = |state: WorkerRunState| {
        panel
            .agents
            .iter()
            .filter(|row| row.worker == Some(state))
            .count()
    };
    let settled = panel
        .agents
        .iter()
        .filter(|row| row.status != TreeStatus::Running)
        .count();
    let resting: Vec<String> = [
        (in_state(WorkerRunState::Paused), "paused"),
        (in_state(WorkerRunState::Idle), "idle"),
        (settled, "settled"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, state)| format!("{count} {state}"))
    .collect();
    let jobs = if resting.is_empty() {
        format!(", jobs {}", panel.jobs.len())
    } else {
        format!(" ({}), jobs {}", resting.join(", "), panel.jobs.len())
    };
    let title = theme
        .fg_style(ThemeColor::Accent)
        .add_modifier(Modifier::BOLD);
    let mut line = vec![
        Span::raw(" "),
        Span::styled(
            format!("agents {}", panel.agents.len()),
            if view.focused {
                title.add_modifier(Modifier::REVERSED)
            } else {
                title
            },
        ),
        Span::styled(jobs, theme.fg_style(ThemeColor::Muted)),
    ];
    if quiet > 0 {
        line.push(Span::styled(
            format!("  {WARN} {quiet} quiet"),
            theme.fg_style(ThemeColor::Warning),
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

/// A role as its row names it.
fn role_label(role: TreeRole) -> &'static str {
    match role {
        TreeRole::Root => "root",
        TreeRole::Left => "L",
        TreeRole::Right => "R",
        TreeRole::Help => "help",
        TreeRole::Integrator => "integrator",
    }
}

/// `scope` in at most `cols` columns: the first paths that fit and `+N`
/// for the rest; a first path too wide keeps its tail. The workspace
/// root (`""`) reads as `.`.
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

/// Elapsed seconds from `start_ms` to `now_ms`.
fn since_secs(start_ms: u64, now_ms: u64) -> u64 {
    now_ms.saturating_sub(start_ms) / 1_000
}

fn agent_line(row: &AgentRow, view: &PanelView<'_>, theme: &Theme) -> Line {
    let muted = theme.fg_style(ThemeColor::Muted);
    let dim = theme.fg_style(ThemeColor::Dim);
    let warning = theme.fg_style(ThemeColor::Warning);
    let quiet = row.quiet_secs(view.stuck_after_secs, view.now_ms);
    let indicator = row.activity.indicator(view.now, view.now_ms);
    let busy = indicator.as_ref().is_some_and(|indicator| indicator.busy);
    let waiting = matches!(
        row.activity,
        AgentActivity::Working {
            phase: TurnPhase::Queued,
            ..
        }
    );
    let active = busy && !waiting;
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
        Span::styled(row.line.tree.clone(), dim),
        Span::styled(row.line.name.clone(), theme.fg_style(ThemeColor::Accent)),
    ];
    if let Some(role) = row.role {
        line.push(Span::styled(format!("  {}", role_label(role)), muted));
    }
    if !row.scope.is_empty() {
        line.push(Span::styled(
            format!("  {}", scope_text(&row.scope, SCOPE_COLS)),
            dim,
        ));
    }
    line.push(Span::styled(format!("  {}", row.line.model), muted));
    match row.worker {
        Some(WorkerRunState::Paused) => line.push(Span::styled("  paused", warning)),
        Some(WorkerRunState::Idle) => line.push(Span::styled("  idle", muted)),
        Some(WorkerRunState::Running | WorkerRunState::Stopped) | None => {}
    }
    if let Some(indicator) = indicator {
        line.push(Span::styled(
            format!("  {}", indicator.text),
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
        let attempts = match retry.max_attempts {
            Some(max) => format!("{}/{max}", retry.attempt),
            None => retry.attempt.to_string(),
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
    if let Some(note) = &row.line.note {
        line.push(Span::styled(format!("  {note}"), dim));
    }
    line
}

fn job_line(job: &JobRow, view: &PanelView<'_>, theme: &Theme) -> Line {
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
        } => {
            line.push(Span::styled(
                format!("workflow {name}"),
                theme.fg_style(ThemeColor::Accent),
            ));
            if let Some(phase) = phase {
                line.push(Span::styled(format!("  {phase}"), muted));
            }
            let progress = if *failed > 0 {
                format!("  {done}/{spawned} done, {failed} failed")
            } else {
                format!("  {done}/{spawned} done")
            };
            line.push(Span::styled(progress, muted));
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
