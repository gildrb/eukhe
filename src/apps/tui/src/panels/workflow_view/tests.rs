use eukhe_types::workflow::{
  WorkflowAgent, WorkflowAgentStatus, WorkflowPhase, WorkflowPhaseState, WorkflowRunSnapshot,
  WorkflowRunState, WorkflowSize,
};
use serde_json::json;

use super::*;
use crate::preferences::theme::{ColorMode, Theme};

fn kb() -> KeybindingsManager {
  KeybindingsManager::new()
}

fn agent(ordinal: u32, label: &str, phase: &str, status: WorkflowAgentStatus) -> WorkflowAgent {
  WorkflowAgent {
    ordinal,
    label: label.to_owned(),
    phase: Some(phase.to_owned()),
    status,
    child_session_id: None,
    note: None,
  }
}

fn run() -> WorkflowRunSnapshot {
  WorkflowRunSnapshot {
    run_id: "14".to_owned(),
    session_id: "s".to_owned(),
    name: "review".to_owned(),
    description: "Review the repo".to_owned(),
    size: WorkflowSize::Medium,
    state: WorkflowRunState::Running,
    phases: vec![
      WorkflowPhase {
        title: "Scan".to_owned(),
        state: WorkflowPhaseState::Done,
      },
      WorkflowPhase {
        title: "Fix".to_owned(),
        state: WorkflowPhaseState::Active,
      },
    ],
    agents: vec![
      WorkflowAgent {
        note: Some("found 2 bugs".to_owned()),
        ..agent(1, "scan api", "Scan", WorkflowAgentStatus::Done)
      },
      agent(2, "fix api", "Fix", WorkflowAgentStatus::Running),
    ],
    spawned: 2,
    done: 1,
    failed: 0,
    concurrency: 6,
    logs: vec!["phase: Fix".to_owned()],
  }
}

fn text(view: &WorkflowView) -> Vec<String> {
  let theme = Theme::builtin("forge", ColorMode::TrueColor);
  view
    .render(&theme, 100, &kb())
    .iter()
    .map(|line| line.iter().map(|span| span.content.as_str()).collect())
    .collect()
}

#[test]
fn the_arrows_walk_the_agents_and_c_then_y_cancels() {
  let mut view = WorkflowView::new(vec![run()], 40);
  assert_eq!(view.handle_key("down", &kb()), WorkflowViewAction::None);
  assert!(text(&view).contains(&"    > * fix api".to_owned()));
  assert_eq!(
    view.handle_key("enter", &kb()),
    WorkflowViewAction::OpenAgents
  );
  assert_eq!(view.handle_key("c", &kb()), WorkflowViewAction::None);
  assert!(text(&view)
    .iter()
    .any(|row| row.contains("Cancel this run")));
  assert_eq!(
    view.handle_key("y", &kb()),
    WorkflowViewAction::Cancel {
      run_id: "14".to_owned()
    }
  );
  assert_eq!(view.handle_key("escape", &kb()), WorkflowViewAction::Close);
}

#[test]
fn selection_and_cancel_stay_visible_past_phases_and_logs() {
  let mut snapshot = run();
  snapshot.agents.extend((3..=12).map(|ordinal| {
    agent(
      ordinal,
      &format!("task {ordinal}"),
      "Fix",
      WorkflowAgentStatus::Running,
    )
  }));
  snapshot.agents.push(WorkflowAgent {
    phase: None,
    ..agent(13, "unphased", "", WorkflowAgentStatus::Queued)
  });
  snapshot.logs = vec!["progress".to_owned(); 5];
  let kb = kb();
  for height in [1, 2, 6, 12] {
    let mut view = WorkflowView::new(vec![snapshot.clone()], height);
    for _ in 1..12 {
      view.handle_key("down", &kb);
    }
    assert!(text(&view).iter().any(|row| row.contains("> * task 12")));
    view.handle_key("down", &kb);
    assert!(text(&view).iter().any(|row| row.contains("> ~ unphased")));
    view.set_error(Some("refresh failed".to_owned()));
    view.handle_key("c", &kb);
    let rows = text(&view);
    assert!(rows.len() <= height);
    assert!(rows
      .iter()
      .any(|row| row.contains("Cancel this run (14)? y: cancel")));
    if height > 1 {
      assert!(rows.iter().any(|row| row.contains("> ~ unphased")));
    }
    assert_eq!(view.handle_key("n", &kb), WorkflowViewAction::None);
    view.handle_key("up", &kb);
    let rows = text(&view);
    assert!(!rows.iter().any(|row| row.contains("Cancel this run")));
    assert!(rows.iter().any(|row| row.contains("> * task 12")));
  }
}

#[test]
fn agent_counts_follow_observed_statuses_not_aggregate_totals() {
  let mut snapshot = run();
  snapshot.agents.extend([
    agent(3, "waiting", "Fix", WorkflowAgentStatus::Queued),
    agent(4, "reused", "Scan", WorkflowAgentStatus::Cached),
    agent(5, "stopped", "Fix", WorkflowAgentStatus::Cancelled),
    agent(6, "broken", "Fix", WorkflowAgentStatus::Failed),
    agent(7, "reused again", "Scan", WorkflowAgentStatus::Cached),
  ]);
  snapshot.spawned = 50;
  snapshot.done = 3;
  snapshot.failed = 2;
  let mut view = WorkflowView::new(vec![snapshot.clone()], 19);
  let rows = text(&view);
  assert!(rows.iter().any(|row| row.contains("7 agents")));
  assert!(rows
    .iter()
    .any(|row| row.contains("1 pending  1 running  1 done  2 cached  1 failed  1 cancelled")));
  snapshot.agents[2].status = WorkflowAgentStatus::Running;
  snapshot.agents[1].status = WorkflowAgentStatus::Cancelled;
  view.apply_runs(vec![snapshot]);
  assert!(text(&view)
    .iter()
    .any(|row| row.contains("0 pending  1 running  1 done  2 cached  1 failed  2 cancelled")));
}

#[test]
fn the_reply_parses_and_counts_running_runs() {
  let runs = parse_workflow_runs(&json!({ "runs": [serde_json::to_value(run()).unwrap()] }))
    .expect("runs list");
  assert_eq!(runs, vec![run()]);
  assert_eq!(running_runs(&runs), 1);
  assert_eq!(parse_workflow_runs(&json!({})), None);
}
