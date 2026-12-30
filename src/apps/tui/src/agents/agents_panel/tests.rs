use std::time::Instant;

use serde_json::{json, Value};

use eukhe_types::workflow::{
  WorkflowPhase, WorkflowPhaseState, WorkflowRunSnapshot, WorkflowRunState, WorkflowSize,
};

use super::*;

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
    format!("5 agents  {WARN} 1 quiet")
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
    format!("5 agents (1 settled), 1 job  {WARN} 1 quiet")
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
fn a_rebuild_over_the_same_feeds_is_equal() {
  let anchor = Instant::now();
  assert_eq!(built(anchor), built(anchor));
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
