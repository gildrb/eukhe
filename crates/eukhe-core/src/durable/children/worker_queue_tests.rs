use eukhe_chord::json::{from_json, JsonValue};

use super::*;

const DEFAULT_WORKER_QUEUE_BOUND: usize = 64;

fn assignment(prompt: &str) -> Assignment {
  Assignment {
    prompt: prompt.to_owned(),
    kind: super::super::host::ChildMessageKind::Task,
    details: serde_json::Map::new(),
    user_entries: Vec::new(),
    forward_cursor: 0,
    items: Vec::new(),
  }
}

fn worker_row(name: &str, task_id: u64, available: bool) -> ChildRow {
  ChildRow {
    task_id,
    rlm_child_id: format!("sub-{task_id}"),
    session_id: format!("session-{task_id}"),
    session_name: name.to_owned(),
    label: name.to_owned(),
    started_at: 0.0,
    run: if available {
      ChildRun::Done {
        answer_preview: None,
        acceptance: None,
        error: None,
        settled: true,
        read: false,
      }
    } else {
      ChildRun::Running {
        acceptance: None,
        stopped: None,
      }
    },
    active_session_id: None,
    session_dir: None,
    model: None,
    replied_since_task: false,
    deletion: None,
    report_submission: None,
    usage: None,
    progress: None,
    reporter: None,
    handback: None,
    phase: None,
    answer: None,
    task: None,
    worker: true,
    patch: None,
  }
}

fn queued(id: u64, target: QueueTarget) -> QueuedAssignment {
  QueuedAssignment {
    id,
    target,
    assignment: assignment("wait"),
    anchor: "call-1".to_owned(),
    max_depth: 2,
    worker_model: None,
    parent_session_id: "parent-session".to_owned(),
  }
}

#[test]
fn a_fresh_worker_name_skips_live_names_and_starts_at_worker() {
  let children = ChildrenState {
    children: [("1".to_owned(), worker_row("worker", 1, false))]
      .into_iter()
      .collect(),
  };
  assert_eq!(fresh_worker_name(&children), "worker-2");
}

#[test]
fn any_worker_choice_takes_the_least_targeted_then_the_lowest_id() {
  let first = worker_row("worker", 1, true);
  let second = worker_row("worker-2", 2, true);
  let busy = worker_row("worker-3", 3, false);
  let workers = [&first, &second, &busy];
  let targeted_twice: Vec<QueuedAssignment> = (1..=2)
    .map(|id| {
      queued(
        id,
        QueueTarget::Worker {
          name: "worker".to_owned(),
        },
      )
    })
    .collect();
  assert_eq!(
    pick_available_worker(&workers, &targeted_twice).map(|row| row.session_name.as_str()),
    Some("worker-2")
  );
  assert_eq!(
    pick_available_worker(&workers, &[]).map(|row| row.session_name.as_str()),
    Some("worker")
  );
}

#[test]
fn a_queued_assignment_is_serialized_with_its_target_and_details() {
  let item = QueuedAssignment {
    id: 7,
    target: QueueTarget::Worker {
      name: "worker".to_owned(),
    },
    assignment: assignment("ship it"),
    anchor: "call-1".to_owned(),
    max_depth: 2,
    worker_model: Some("faux/faux-1".to_owned()),
    parent_session_id: "parent-session".to_owned(),
  };
  let state = WorkersState {
    cursor: 3,
    paused: false,
    queue: vec![item],
    next_id: 7,
  };
  let encoded = JsonValue::from(serde_json::to_value(&state).unwrap());
  let decoded: WorkersState = from_json(&encoded).unwrap();
  assert_eq!(decoded, state);
}

#[test]
fn a_configured_bound_limits_the_waiting_queue() {
  let mut state = WorkersState::default();
  assert!(queue_item(&mut state, queued(1, QueueTarget::Any), 0, 0).is_err());
  assert_eq!(state.queue.len(), 0);
  assert!(queue_item(&mut state, queued(1, QueueTarget::Any), 0, 1).is_ok());
  let before = state.clone();
  assert!(queue_item(&mut state, queued(2, QueueTarget::Any), 0, 1).is_err());
  assert_eq!(state, before);
}

#[test]
#[ignore = "measurement: prints scheduler plan cost; not a correctness gate"]
fn measure_plan_item_cost() {
  let children = ChildrenState {
    children: (1..=8u64)
      .map(|id| (id.to_string(), worker_row(&format!("w{id}"), id, true)))
      .collect(),
  };
  let queue: Vec<QueuedAssignment> = (1..=64).map(|id| queued(id, QueueTarget::Any)).collect();
  let rounds = 200usize;
  let start = std::time::Instant::now();
  let mut picked = 0usize;
  for _ in 0..rounds {
    for item in &queue {
      if let Some(Plan::Assign { worker }) = plan_item(item, &queue, &children) {
        picked += worker.len();
      }
    }
  }
  let per_call = start.elapsed().as_nanos() as f64 / (rounds * queue.len()) as f64;
  eprintln!(
    "plan_item with 8 available workers, 64 queued: {per_call:.0} ns/call (picked {picked})"
  );
  assert!(picked > 0);
}

#[test]
fn a_full_queue_refuses_an_assignment_without_changing_the_queue() {
  let mut state = WorkersState {
    cursor: 1,
    paused: false,
    queue: (1..=u64::try_from(DEFAULT_WORKER_QUEUE_BOUND).unwrap())
      .map(|id| queued(id, QueueTarget::Any))
      .collect(),
    next_id: u64::try_from(DEFAULT_WORKER_QUEUE_BOUND).unwrap(),
  };
  let before = state.clone();
  let refused = queue_item(
    &mut state,
    queued(before.next_id + 1, QueueTarget::Any),
    9,
    DEFAULT_WORKER_QUEUE_BOUND,
  );
  assert!(refused.is_err());
  assert_eq!(state, before);
}
