use std::time::Instant;

use serde_json::{json, Value};

use eukhe_types::workflow::{
  WorkflowAgentStatus, WorkflowPhase, WorkflowPhaseState, WorkflowRunSnapshot, WorkflowRunState,
  WorkflowSize,
};

use super::*;
use crate::render::view::AgentView;

const NOW: &str = "2026-10-21T10:00:00.000Z";

fn ms(iso: &str) -> u64 {
  wall_ms(iso).expect("an RFC 3339 time")
}

fn at(clock: &str) -> String {
  format!("2026-10-21T{clock}.000Z")
}

fn root() -> SessionIdentity {
  SessionIdentity::new(Some("s1".to_string()), Some("sess-1".to_string()), None)
}

fn child(id: &str, name: &str, status: &str, parent: &str, extra: &Value) -> Value {
  let mut summary = json!({
      "sessionId": format!("{id}-sess"),
      "activeSessionId": format!("{id}-live"),
      "sessionName": name,
      "runtimeKind": "subagent",
      "rlmChildId": format!("sub-{id}"),
      "parentActiveSessionId": parent,
  });
  let mut entry = json!({ "agentId": id, "status": status });
  for (key, value) in extra.as_object().expect("object") {
    match key.strip_prefix("entry.") {
      Some(entry_key) => entry[entry_key] = value.clone(),
      None => summary[key] = value.clone(),
    }
  }
  entry["summary"] = summary;
  entry
}

fn roster() -> Vec<Value> {
  vec![
    json!({ "agentId": "s1", "status": "running",
                "summary": { "sessionId": "sess-1", "activeSessionId": "s1", "runtimeKind": "top-level" } }),
    child(
      "a",
      "worker-1",
      "running",
      "s1",
      &json!({
          "created": at("09:58:00"),
          "model": { "id": "local/qwen3.8-27b" },
          "thinkingLevel": "high",
          "isStreaming": true,
          "isRunningTools": true,
          "currentTool": { "name": "bash", "startedAt": at("09:59:50") },
          "contextUsage": { "tokens": 12_000, "contextWindow": 128_000, "percent": 9.375 },
          "usage": { "cost": 0.031 },
          "note": "list crates/eukhe-tui",
          "entry.lastHeardFromAt": at("09:59:58"),
      }),
    ),
    child(
      "b",
      "worker-2",
      "running",
      "a-live",
      &json!({
          "created": at("09:59:00"),
          "isStreaming": true,
          "retry": { "attempt": 2, "maxAttempts": 5, "retryAt": at("10:00:08"), "error": "overloaded" },
          "entry.lastHeardFromAt": at("09:59:59"),
      }),
    ),
    child(
      "c",
      "worker-3",
      "running",
      "s1",
      &json!({
          "created": at("09:57:00"),
          "isStreaming": true,
          "lastActivityAt": at("09:58:00"),
          "entry.lastHeardFromAt": at("09:58:30"),
      }),
    ),
    child(
      "d",
      "worker-4",
      "running",
      "s1",
      &json!({
          "created": at("09:00:00"),
          "quotaPark": { "resumeAt": at("12:00:00"), "provider": "anthropic" },
      }),
    ),
    child(
      "e",
      "worker-5",
      "idle",
      "s1",
      &json!({ "created": at("09:00:00") }),
    ),
    child(
      "f",
      "worker-6",
      "running",
      "s1",
      &json!({ "entry.queuedChild": true, "entry.statusLabel": "queued" }),
    ),
  ]
}

fn line(tree: &str, name: &str, status: &str, depth: usize, model: &str) -> RosterLine {
  RosterLine {
    tree: tree.to_string(),
    name: name.to_string(),
    status: status.to_string(),
    admission: None,
    depth,
    model: model.to_string(),
    note: None,
  }
}

fn sources(workers: &[SessionWorker]) -> PanelSources<'_> {
  PanelSources {
    bash: &[],
    workflows: &[],
    workers,
    session_jobs: &[],
    direct_tasks: 0,
    pending_reports: 0,
  }
}

#[test]
fn terminal_workers_leave_only_their_pending_reports_and_running_jobs() {
  let now = Instant::now();
  let workers = [SessionWorker {
    active_session_id: "a-live".to_owned(),
    session_id: "a-sess".to_owned(),
    name: "worker".to_owned(),
    state: WorkerRunState::Finished,
  }];
  let jobs = [
    session_job("cell-1", WaitingJobKind::Cell, "collect"),
    session_job("shell-2", WaitingJobKind::Shell, "check"),
  ];
  let roster = [child(
    "a",
    "worker",
    "running",
    "s1",
    &json!({"isStreaming": true}),
  )];
  let build = |pending_reports, session_jobs: &[WaitingJob]| {
    AgentsPanel::build(
      &roster,
      &root(),
      &PanelSources {
        session_jobs,
        pending_reports,
        ..sources(&workers)
      },
      now,
      ms(NOW),
    )
  };
  let view = PanelView {
    mode: PinnedAgents::Collapsed,
    stuck_after_secs: DEFAULT_STUCK_AFTER_SECS,
    focused: false,
    open_key: "",
    expand_key: "",
    expand_reach: ExpandReach::Blocked,
    frame: 0,
    now,
    now_ms: ms(NOW),
  };
  let theme = Theme::builtin("forge", crate::preferences::theme::ColorMode::TrueColor);
  let lines = render_agents_panel(&build(1, &jobs), &view, &theme, 100);
  let text = |line: &Line| {
    line
      .iter()
      .map(|span| span.content.as_str())
      .collect::<String>()
  };
  assert_eq!(text(&lines[0]).trim(), "2 jobs, 1 report pending");
  assert!(text(&lines[1]).contains("cell cell-1  collect"));
  assert!(text(&lines[2]).contains("shell shell-2  check"));
  assert!(build(1, &[]).shown(view.mode));
  assert!(!build(0, &[]).shown(view.mode));
}

#[test]
fn the_title_hides_empty_categories_and_preserves_active_counts() {
  let now = Instant::now();
  let view = PanelView {
    mode: PinnedAgents::Collapsed,
    stuck_after_secs: DEFAULT_STUCK_AFTER_SECS,
    focused: false,
    open_key: "",
    expand_key: "",
    expand_reach: ExpandReach::Blocked,
    frame: 0,
    now,
    now_ms: ms(NOW),
  };
  let theme = Theme::builtin("forge", crate::preferences::theme::ColorMode::TrueColor);
  let title = |panel: &AgentsPanel, width: usize| -> String {
    render_agents_panel(panel, &view, &theme, width)
      .first()
      .map_or_default(|line| {
        line
          .iter()
          .map(|span| span.content.as_str())
          .collect::<String>()
      })
      .trim()
      .to_string()
  };
  let job = |command: &str| JobRow::Bash {
    command: command.to_string(),
    started_ms: None,
  };
  let agents_only = built(now);
  assert_eq!(
    title(&agents_only, 100),
    format!("5 agents  {WARN} 1 quiet  2 active  2 waiting  1 queued  4 direct, 1 nested")
  );
  let jobs_only = AgentsPanel {
    jobs: vec![job("one"), job("two")],
    pending_reports: 1,
    ..AgentsPanel::default()
  };
  assert_eq!(title(&jobs_only, 100), "2 jobs, 1 report pending");
  let mut mixed = AgentsPanel {
    jobs: vec![job("one")],
    ..AgentsPanel::default()
  };
  mixed.agents = agents_only.agents;
  mixed.running_direct = agents_only.running_direct;
  mixed.running_nested = agents_only.running_nested;
  mixed.queued = agents_only.queued;
  let mut settled = mixed.agents[0].clone();
  settled.status = TreeStatus::Finished;
  mixed.agents.push(settled);
  assert_eq!(
    title(&mixed, 100),
    format!("5 agents (1 settled), 1 job  {WARN} 1 quiet  2 active  2 waiting  1 queued  4 direct, 1 nested")
  );
  assert!(title(&mixed, 12).ends_with(ELLIPSIS));
  assert!(title(&mixed, 12).chars().count() <= 12);
}

#[test]
fn paused_workers_do_not_inflate_live_counts_while_roster_rows_arrive() {
  let workers = [SessionWorker {
    active_session_id: "a-live".to_owned(),
    session_id: "a-sess".to_owned(),
    name: "worker".to_owned(),
    state: WorkerRunState::Paused,
  }];
  let panel = AgentsPanel::build(
    &[child(
      "a",
      "worker",
      "running",
      "s1",
      &json!({ "currentTool": {"name": "bash"} }),
    )],
    &root(),
    &PanelSources {
      direct_tasks: 2,
      ..sources(&workers)
    },
    Instant::now(),
    ms(NOW),
  );
  assert_eq!(panel.running_direct, 1);
  assert_eq!(panel.agents[0].activity, AgentActivity::Idle);
  assert_eq!(panel.agents[0].tool, None);
}

fn built(anchor: Instant) -> AgentsPanel {
  AgentsPanel::build(&roster(), &root(), &sources(&[]), anchor, ms(NOW))
}

#[test]
fn running_agents_map_to_their_rows() {
  let anchor = Instant::now();
  let since = |clock: &str| instant_at(anchor, ms(NOW), ms(&at(clock)));
  let expected = vec![
    AgentRow {
      line: RosterLine {
        note: Some("list crates/eukhe-tui".to_string()),
        ..line("|- ", "worker-1", "running", 1, "qwen3.8-27b:high")
      },
      status: TreeStatus::Running,
      role: None,
      scope: Vec::new(),
      elapsed_secs: None,
      activity: AgentActivity::Working {
        phase: TurnPhase::RunningTool,
        since: since("09:58:00"),
      },
      tool: Some(ToolRun {
        name: "bash".to_string(),
        started_ms: Some(ms(&at("09:59:50"))),
      }),
      retry: None,
      context: Some(ContextUsage {
        tokens: 12_000,
        context_window: 128_000,
      }),
      cost: Some(0.031),
      heard_ms: Some(ms(&at("09:59:58"))),
      worker: None,
    },
    AgentRow {
      line: line("|  `- ", "worker-2", "running", 2, "-"),
      status: TreeStatus::Running,
      role: None,
      scope: Vec::new(),
      elapsed_secs: None,
      activity: AgentActivity::Working {
        phase: TurnPhase::Retrying,
        since: since("09:59:00"),
      },
      tool: None,
      retry: Some(RetryWait {
        attempt: 2,
        max_attempts: Some(5),
        retry_at: at("10:00:08"),
        error: "overloaded".to_string(),
      }),
      context: None,
      cost: None,
      heard_ms: Some(ms(&at("09:59:59"))),
      worker: None,
    },
    AgentRow {
      line: line("|- ", "worker-3", "running", 1, "-"),
      status: TreeStatus::Running,
      role: None,
      scope: Vec::new(),
      elapsed_secs: None,
      activity: AgentActivity::Working {
        phase: TurnPhase::Thinking,
        since: since("09:57:00"),
      },
      tool: None,
      retry: None,
      context: None,
      cost: None,
      heard_ms: Some(ms(&at("09:58:30"))),
      worker: None,
    },
    AgentRow {
      line: line("|- ", "worker-4", "running", 1, "-"),
      status: TreeStatus::Running,
      role: None,
      scope: Vec::new(),
      elapsed_secs: None,
      activity: AgentActivity::Parked(QuotaPark {
        resume_at: at("12:00:00"),
        provider: Some("anthropic".to_string()),
      }),
      tool: None,
      retry: None,
      context: None,
      cost: None,
      heard_ms: Some(ms(&at("09:00:00"))),
      worker: None,
    },
    AgentRow {
      line: line("`- ", "worker-6", "queued", 1, "-"),
      status: TreeStatus::Running,
      role: None,
      scope: Vec::new(),
      elapsed_secs: None,
      activity: AgentActivity::Working {
        phase: TurnPhase::Queued,
        since: anchor,
      },
      tool: None,
      retry: None,
      context: None,
      cost: None,
      heard_ms: None,
      worker: None,
    },
  ];
  assert_eq!(
    built(anchor),
    AgentsPanel {
      agents: expected,
      jobs: Vec::new(),
      running_direct: 4,
      running_nested: 1,
      queued: 1,
      pending_reports: 0,
    }
  );
}

#[test]
fn quiet_agents_are_the_working_ones_past_the_threshold() {
  let panel = built(Instant::now());
  let quiet = |threshold: u64| -> Vec<Option<u64>> {
    panel
      .agents
      .iter()
      .map(|row| row.quiet_secs(threshold, ms(NOW)))
      .collect()
  };
  assert_eq!(
    [quiet(60), quiet(1), quiet(0)],
    [
      vec![None, None, Some(90), None, None],
      vec![Some(2), None, Some(90), None, None],
      vec![None, None, None, None, None],
    ]
  );
}

fn bash(id: &str, command: &str, status: &str, started_at: Option<&str>) -> BashActivity {
  BashActivity {
    id: id.to_string(),
    command: command.to_string(),
    pid: None,
    started_at: started_at.map(str::to_string),
    status: crate::panels::bash_view::BashStatus::parse(status.to_string()),
    exit_code: None,
    duration_ms: None,
  }
}

fn workflow(name: &str, state: WorkflowRunState) -> WorkflowRunSnapshot {
  WorkflowRunSnapshot {
    run_id: format!("run-{name}"),
    session_id: "sess-1".to_string(),
    name: name.to_string(),
    description: String::new(),
    size: WorkflowSize::Small,
    state,
    phases: vec![
      WorkflowPhase {
        title: "plan".to_string(),
        state: WorkflowPhaseState::Done,
      },
      WorkflowPhase {
        title: "list".to_string(),
        state: WorkflowPhaseState::Active,
      },
    ],
    agents: Vec::new(),
    spawned: 3,
    done: 1,
    failed: 1,
    concurrency: 3,
    logs: Vec::new(),
  }
}

#[test]
fn running_shells_session_jobs_and_workflow_runs_are_jobs() {
  let shells = [
    bash("b1", "cargo build", "running", Some(&at("09:59:30"))),
    bash("b2", "ls", "exited", Some(&at("09:00:00"))),
  ];
  let runs = [
    workflow("crates", WorkflowRunState::Running),
    workflow("old", WorkflowRunState::Done),
  ];
  let session_jobs = [session_job("cell-1", WaitingJobKind::Cell, "train model")];
  let panel = AgentsPanel::build(
    &[],
    &root(),
    &PanelSources {
      bash: &shells,
      workflows: &runs,
      workers: &[],
      session_jobs: &session_jobs,
      direct_tasks: 0,
      pending_reports: 0,
    },
    Instant::now(),
    ms(NOW),
  );
  assert_eq!(
    panel,
    AgentsPanel {
      agents: Vec::new(),
      jobs: vec![
        JobRow::Bash {
          command: "cargo build".to_string(),
          started_ms: Some(ms(&at("09:59:30"))),
        },
        JobRow::Session {
          kind: WaitingJobKind::Cell,
          id: JobId::new("cell-1").expect("a job id"),
          label: "train model".to_string(),
          started_ms: Some(ms(&at("09:47:57"))),
        },
        JobRow::Workflow {
          name: "crates".to_string(),
          phase: Some("list".to_string()),
          done: 1,
          failed: 1,
          spawned: 3,
          concurrency: 3,
          running: 0,
          queued: 0,
          cached: 0,
          cancelled: 0,
        },
      ],
      ..AgentsPanel::default()
    }
  );
}

fn session_job(id: &str, kind: WaitingJobKind, label: &str) -> WaitingJob {
  WaitingJob {
    id: JobId::new(id).expect("a job id"),
    kind,
    label: label.to_string(),
    started_at_ms: Some(ms(&at("09:47:57"))),
  }
}

#[test]
fn the_block_shows_while_anything_runs() {
  let agents = built(Instant::now());
  let jobs = AgentsPanel {
    agents: Vec::new(),
    jobs: vec![JobRow::Bash {
      command: "ls".to_string(),
      started_ms: None,
    }],
    ..AgentsPanel::default()
  };
  let empty = AgentsPanel::default();
  let shown: Vec<[bool; 3]> = [&agents, &jobs, &empty]
    .iter()
    .map(|panel| {
      [
        PinnedAgents::Off,
        PinnedAgents::Collapsed,
        PinnedAgents::Full,
      ]
      .map(|mode| panel.shown(mode))
    })
    .collect();
  assert_eq!(
    shown,
    [
      [false, true, true],
      [false, true, true],
      [false, false, false]
    ]
  );
}

#[test]
fn the_mode_toggles_and_parses() {
  assert_eq!(
    [
      PinnedAgents::Off,
      PinnedAgents::Collapsed,
      PinnedAgents::Full
    ]
    .map(PinnedAgents::toggled),
    [
      PinnedAgents::Collapsed,
      PinnedAgents::Full,
      PinnedAgents::Collapsed
    ]
  );
  assert_eq!(
    ["off", "collapsed", "full", "bogus"].map(PinnedAgents::parse),
    [
      PinnedAgents::Off,
      PinnedAgents::Collapsed,
      PinnedAgents::Full,
      PinnedAgents::Collapsed
    ]
  );
}

fn node(
  id: &str,
  status: &str,
  parent: &str,
  (role, scope, path): (&str, &[&str], &str),
  extra: &Value,
) -> Value {
  let mut fields = extra.clone();
  fields["treeRole"] = json!(role);
  fields["treeScope"] = json!(scope);
  fields["treePath"] = json!(path);
  child(id, &format!("tree-{id}"), status, parent, &fields)
}

#[test]
fn settled_nodes_stay_while_their_tree_runs() {
  let anchor = Instant::now();
  let roster = |root_status: &str| {
    let root_fields = if root_status == "running" {
      json!({ "created": at("09:50:00"), "isStreaming": true,
                    "entry.lastHeardFromAt": at("09:59:59") })
    } else {
      json!({ "treeStatus": "finished", "created": at("09:50:00"),
                    "lastActivityAt": at("09:59:00") })
    };
    vec![
      node("root", root_status, "s1", ("root", &[""], ""), &root_fields),
      node(
        "l",
        "idle",
        "root-live",
        ("left", &["src"], "L"),
        &json!({ "treeStatus": "finished", "created": at("09:51:00"),
                         "lastActivityAt": at("09:53:30"), "usage": { "cost": 0.5 } }),
      ),
    ]
  };
  let build =
    |status: &str| AgentsPanel::build(&roster(status), &root(), &sources(&[]), anchor, ms(NOW));
  let settled_leaf = AgentRow {
    line: line("   `- ", "tree-l", "idle", 2, "-"),
    status: TreeStatus::Finished,
    role: Some(TreeRole::Left),
    scope: vec!["src".to_string()],
    elapsed_secs: Some(150),
    activity: AgentActivity::Idle,
    tool: None,
    retry: None,
    context: None,
    cost: Some(0.5),
    heard_ms: None,
    worker: None,
  };
  assert_eq!(
    [build("running"), build("idle")],
    [
      AgentsPanel {
        agents: vec![
          AgentRow {
            line: line("`- ", "tree-root", "running", 1, "-"),
            status: TreeStatus::Running,
            role: Some(TreeRole::Root),
            scope: vec![String::new()],
            elapsed_secs: None,
            activity: AgentActivity::Working {
              phase: TurnPhase::Thinking,
              since: instant_at(anchor, ms(NOW), ms(&at("09:50:00"))),
            },
            tool: None,
            retry: None,
            context: None,
            cost: None,
            heard_ms: Some(ms(&at("09:59:59"))),
            worker: None,
          },
          settled_leaf,
        ],
        jobs: Vec::new(),
        running_direct: 1,
        ..AgentsPanel::default()
      },
      AgentsPanel::default(),
    ]
  );
}

#[test]
fn a_scope_shortens_to_fit() {
  let scope =
    |paths: &[&str]| -> Vec<String> { paths.iter().map(|path| (*path).to_string()).collect() };
  assert_eq!(
    [
      scope_text(&scope(&[""]), SCOPE_COLS),
      scope_text(&scope(&["docs", "src"]), SCOPE_COLS),
      scope_text(
        &scope(&["crates/eukhe-daemon", "crates/eukhe-types"]),
        SCOPE_COLS
      ),
      scope_text(
        &scope(&["crates/eukhe-daemon/src/worker/summary.rs"]),
        SCOPE_COLS
      ),
      scope_text(
        &scope(&["crates/eukhe-daemon/src/worker/summary.rs", "docs"]),
        20
      ),
    ],
    [
      ".".to_string(),
      "docs src".to_string(),
      "crates/eukhe-daemon +1".to_string(),
      "...-daemon/src/worker/summary.rs".to_string(),
      "...ker/summary.rs +1".to_string(),
    ]
  );
}

fn dock(view: &mut AgentView, width: usize) -> Vec<String> {
  view
    .render_dock(width)
    .into_iter()
    .map(|line| line.iter().map(|span| span.content.as_str()).collect())
    .collect()
}

#[test]
fn retained_relatives_need_terminal_evidence_for_an_outcome() {
  let mut view = AgentView::new(Theme::builtin(
    "forge",
    crate::preferences::theme::ColorMode::TrueColor,
  ));
  view.pinned_agents = PinnedAgents::Full;
  let roster = [
    child("a", "parent", "running", "s1", &json!({})),
    child(
      "b",
      "missing",
      "idle",
      "a-live",
      &json!({
        "created": at("09:59:00"), "lastActivityAt": at("09:59:59")
      }),
    ),
    child(
      "c",
      "stale",
      "inactive",
      "a-live",
      &json!({
        "treeStatus": "running", "isStreaming": true, "admission": "generating"
      }),
    ),
    child(
      "d",
      "success",
      "idle",
      "a-live",
      &json!({"taskState": "completed"}),
    ),
    child(
      "e",
      "failure",
      "idle",
      "a-live",
      &json!({"taskState": "error"}),
    ),
    child(
      "f",
      "aborted",
      "inactive",
      "a-live",
      &json!({"treeStatus": "cancelled"}),
    ),
  ];
  view.agents_panel = AgentsPanel::build(&roster, &root(), &sources(&[]), Instant::now(), ms(NOW));
  assert_eq!(view.agents_panel.running_nested, 0);
  for row in &view.agents_panel.agents[1..3] {
    assert_eq!(row.elapsed_secs, None);
    assert_eq!(row.activity, AgentActivity::Idle);
  }
  let lines = dock(&mut view, 120);
  assert!(lines[0].contains("1 agent (1 idle, 1 inactive, 3 settled)"));
  assert!(lines[2].contains("missing  idle"));
  assert!(lines[3].contains("stale  inactive"));
  assert!(lines[4].contains("success  finished"));
  assert!(lines[5].contains("failure  failed"));
  assert!(lines[6].contains("aborted  cancelled"));
}

#[test]
fn only_provider_admission_distinguishes_generation_from_other_work() {
  let mut view = AgentView::new(Theme::builtin(
    "forge",
    crate::preferences::theme::ColorMode::TrueColor,
  ));
  view.pinned_agents = PinnedAgents::Full;
  let running = |name, extra: Value| child(name, name, "running", "s1", &extra);
  let roster = [
    running(
      "child",
      json!({"entry.queuedChild": true, "admission": "generating"}),
    ),
    running(
      "provider",
      json!({"admission": "queued", "isStreaming": true}),
    ),
    running("admitted", json!({"admission": "generating"})),
    running("stream", json!({"isStreaming": true})),
    running("tool", json!({"isRunningTools": true})),
    running("unknown", json!({"admission": "unknown"})),
  ];
  view.agents_panel = AgentsPanel::build(&roster, &root(), &sources(&[]), Instant::now(), ms(NOW));
  let lines = dock(&mut view, 120);
  assert!(lines[0].contains("2 active  1 generating  1 waiting  1 queued  1 provider queued"));
  assert!(lines[1].contains("child  Child queued"));
  assert!(lines[2].contains("provider  Provider queued"));
  assert!(lines[3].contains("admitted  Generating"));
  assert!(lines[4].contains("stream  Thinking"));
  assert!(lines[5].contains("tool  Executing"));
  assert!(lines[6].contains("unknown  Waiting"));
}

#[test]
fn swarm_progress_distinguishes_cached_and_cancelled_from_done_and_failed() {
  let mut run = workflow("audit", WorkflowRunState::Running);
  run.agents = [
    WorkflowAgentStatus::Done,
    WorkflowAgentStatus::Failed,
    WorkflowAgentStatus::Cached,
    WorkflowAgentStatus::Cancelled,
  ]
  .into_iter()
  .zip(1..)
  .map(|(status, ordinal)| eukhe_types::workflow::WorkflowAgent {
    ordinal,
    label: format!("check {ordinal}"),
    child_session_id: None,
    phase: None,
    note: None,
    status,
  })
  .collect();
  let mut view = AgentView::new(Theme::builtin(
    "forge",
    crate::preferences::theme::ColorMode::TrueColor,
  ));
  view.agents_panel.jobs.push(workflow_job(&run));
  let text = dock(&mut view, 140).join("\n");
  assert!(
    text.contains("1 failed, 1 cancelled, 1 cached  1/3 done"),
    "{text}"
  );
}

#[test]
fn swarm_assignments_follow_sessions_through_completion_and_cancellation() {
  let mut run = workflow("audit", WorkflowRunState::Running);
  run.run_id = "17".to_owned();
  run.agents = [(1, "parser checks", "a"), (2, "budget proof", "b")]
    .map(
      |(ordinal, label, id)| eukhe_types::workflow::WorkflowAgent {
        ordinal,
        label: label.to_owned(),
        child_session_id: Some(format!("{id}-sess")),
        phase: None,
        note: None,
        status: WorkflowAgentStatus::Running,
      },
    )
    .into();
  let mut rows = [
    child(
      "b",
      "wf17-2",
      "running",
      "s1",
      &json!({"isStreaming": true}),
    ),
    child(
      "a",
      "wf17-1",
      "running",
      "s1",
      &json!({"isStreaming": true}),
    ),
  ];
  let mut view = AgentView::new(Theme::builtin(
    "forge",
    crate::preferences::theme::ColorMode::TrueColor,
  ));
  let mut render = |run: &WorkflowRunSnapshot, rows: &[Value], count| {
    view.agents_panel = AgentsPanel::build(
      rows,
      &root(),
      &PanelSources {
        workflows: std::slice::from_ref(run),
        ..sources(&[])
      },
      Instant::now(),
      ms(NOW),
    );
    assert_eq!(view.agents_panel.running_direct, count);
    dock(&mut view, 54).join("\n")
  };
  let both = render(&run, &rows, 2);
  assert!(
    both.contains("Swarm") && both.contains("2 agents"),
    "{both}"
  );
  assert!(
    both.contains("parser checks") && both.contains("budget proof") && !both.contains("wf17-"),
    "{both}"
  );
  run.agents[0].status = WorkflowAgentStatus::Done;
  run.done = 1;
  rows[1]["status"] = json!("idle");
  let one = render(&run, &rows, 1);
  assert!(
    one.contains("budget proof") && !one.contains("parser checks"),
    "{one}"
  );
  run.agents[1].status = WorkflowAgentStatus::Cancelled;
  run.state = WorkflowRunState::Cancelled;
  rows[0]["status"] = json!("idle");
  let none = render(&run, &rows, 0);
  assert!(
    !none.contains("Swarm") && !none.contains("budget proof"),
    "{none}"
  );
}

#[test]
fn mixed_work_in_the_dock_keeps_tasks_progress_and_expansion_reachable() {
  let mut run = workflow("audit", WorkflowRunState::Running);
  run.concurrency = 12;
  run.agents = [
    WorkflowAgentStatus::Running,
    WorkflowAgentStatus::Queued,
    WorkflowAgentStatus::Cached,
    WorkflowAgentStatus::Cancelled,
    WorkflowAgentStatus::Done,
    WorkflowAgentStatus::Failed,
  ]
  .into_iter()
  .enumerate()
  .map(|(index, status)| eukhe_types::workflow::WorkflowAgent {
    ordinal: u32::try_from(index + 1).expect("small fixture"),
    label: if index == 0 {
      "review\nparser"
    } else {
      "other"
    }
    .to_owned(),
    child_session_id: (index == 0).then(|| "a-sess".to_owned()),
    phase: None,
    note: None,
    status,
  })
  .collect();
  run.done = 2;
  run.failed = 2;
  run.spawned = 5;
  let mut view = AgentView::new(Theme::builtin(
    "forge",
    crate::preferences::theme::ColorMode::TrueColor,
  ));
  view.stuck_after_secs = 0;
  let jobs = [session_job("cell-1", WaitingJobKind::Cell, "train model")];
  view.agents_panel = AgentsPanel::build(
    &roster()[..5],
    &root(),
    &PanelSources {
      workflows: &[run],
      session_jobs: &jobs,
      ..sources(&[])
    },
    Instant::now(),
    ms(NOW),
  );
  let lines = dock(&mut view, 80);
  assert!(lines[0].contains("4 agents, 2 jobs  2 active  2 waiting  3 direct, 1 nested"));
  assert!(
    lines[1].contains("worker-1")
      && lines[1].contains("bash")
      && lines[1].contains("review parser")
  );
  assert!(lines[2].contains("worker-2") && lines[2].contains("overloaded"));
  assert!(lines[3].contains("workflow audit  1/12 running, 1 queued, 1 failed, 1 cancelled"));
  assert!(lines[4].contains("3 more") && lines[4].contains("expand"));
  view.pinned_agents = view.pinned_agents.toggled();
  let lines = dock(&mut view, 150);
  assert!(lines[4].contains("worker-4") && lines[4].contains("Parked"));
  assert!(lines[5].contains("cell cell-1  train model"));
  assert!(lines[6].contains("1 cached  1/5 done  list  /workflows"));
  view.agents_panel = AgentsPanel::default();
  let empty = dock(&mut view, 80).join("\n");
  assert!(
    !empty.contains("worker-1") && !empty.contains("audit") && !empty.contains("train model")
  );
}

#[test]
fn long_names_and_scope_leave_room_for_work_in_short_rows() {
  let mut view = AgentView::new(Theme::builtin(
    "forge",
    crate::preferences::theme::ColorMode::TrueColor,
  ));
  let entry = child(
    "a",
    "检查-very-long-agent-name",
    "running",
    "s1",
    &json!({
      "treeRole": "left", "treeScope": ["an/extremely/long/path"],
      "currentTool": {"name": "bash"}, "note": "scan imports"
    }),
  );
  view.agents_panel = AgentsPanel::build(&[entry], &root(), &sources(&[]), Instant::now(), ms(NOW));
  let lines = dock(&mut view, 45);
  assert!(
    lines[1].contains("检查") && lines[1].contains("bash") && lines[1].contains("scan imports")
  );
  let panel = PanelView {
    mode: PinnedAgents::Collapsed,
    stuck_after_secs: 0,
    focused: false,
    open_key: "",
    expand_key: "",
    expand_reach: ExpandReach::Blocked,
    frame: 0,
    now: Instant::now(),
    now_ms: ms(NOW),
  };
  for width in 0..=45 {
    let rows = render_agents_panel(&view.agents_panel, &panel, &view.theme, width);
    assert!(rows.iter().all(|row| line_width(row) <= width));
  }
}
