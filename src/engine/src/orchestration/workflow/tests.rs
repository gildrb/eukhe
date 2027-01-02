use eukhe_bend::rules::agent_tree::{Info, Lim, Node, Status};
use eukhe_types::workflow::{WorkflowAgentStatus, WorkflowLimits, WorkflowRunState, WorkflowSize};
use serde_json::json;

use super::batch::{
  crown, place, plan, wave, Batch, BatchRefusal, LeafPlace, Limit, Outcome, Room, Wave,
};
use super::batch_doc::Batches;
use super::globals::{
  admit, agent_options, resume_key, spawn_kwargs, start_group, Access, Admission, AgentOptions,
  GroupSite, GroupStart, Spawn, WorkflowOptionError, Writing,
};
use super::meta::WorkflowMeta;
use super::run_doc::{AgentRow, RunRecord};
use super::run_task::RunReport;
use super::tree::{self, Facts, Written};

fn run(concurrency: u32, resume_from: Option<&str>) -> RunRecord {
  RunRecord::start(
    WorkflowMeta {
      name: "t".to_owned(),
      description: "d".to_owned(),
      phases: Vec::new(),
    },
    WorkflowSize::Small,
    WorkflowLimits { concurrency },
    0.0,
    resume_from.map(str::to_owned),
    "1".to_owned(),
  )
}

fn row(ordinal: u32, prompt: &str) -> AgentRow {
  AgentRow {
    ordinal,
    label: prompt.to_owned(),
    phase: None,
    status: WorkflowAgentStatus::Queued,
    key: resume_key(prompt, &json!({}), 0),
    child_name: Some(format!("wf1-{ordinal}")),
    retries: Vec::new(),
    child_session_id: None,
    result: None,
    note: None,
    batch: None,
  }
}

#[test]
fn sequential_agents_have_no_lifetime_total() {
  let mut record = run(2, None);
  for ordinal in 1..=64 {
    let prompt = format!("agent {ordinal}");
    let (action, _) = admit(&mut record, None, row(ordinal, &prompt));
    assert_eq!(action, Admission::Run);
    let agent = record.agents.get_mut(&ordinal).expect("admitted");
    agent.status = WorkflowAgentStatus::Done;
    agent.result = Some(json!(prompt));
  }
  assert_eq!(record.spawned(), 64);
  assert_eq!(
    admit(&mut record, None, row(64, "agent 64")).0,
    Admission::Answer,
  );
}

#[test]
fn a_resume_takes_finished_agents_from_the_earlier_run_without_counting_them() {
  let mut earlier = run(2, None);
  let mut done = row(1, "a");
  done.status = WorkflowAgentStatus::Done;
  done.result = Some(json!("answer a"));
  earlier.agents.insert(1, done);
  let mut failed = row(2, "b");
  failed.status = WorkflowAgentStatus::Failed;
  earlier.agents.insert(2, failed);

  let mut record = run(1, Some("1"));
  let cached = AgentRow {
    status: WorkflowAgentStatus::Cached,
    child_name: None,
    result: Some(json!("answer a")),
    ..row(1, "a")
  };
  assert_eq!(
    admit(&mut record, Some(&earlier), row(1, "a")),
    (Admission::Answer, &cached)
  );
  assert_eq!(
    admit(&mut record, Some(&earlier), row(2, "b")),
    (Admission::Run, &row(2, "b"))
  );
  assert_eq!(record.spawned(), 1);
}

#[test]
fn the_resume_key_tells_occurrences_and_options_apart() {
  let first = resume_key("p", &json!({"label": "x"}), 0);
  assert_ne!(first, resume_key("p", &json!({"label": "x"}), 1));
  assert_ne!(first, resume_key("p", &json!({"label": "y"}), 0));
  assert_eq!(first, resume_key("p", &json!({"label": "x"}), 0));
}

fn room() -> Room {
  Room {
    path: String::new(),
    limit: None,
    deadline: None,
  }
}

fn writers(scopes: &[&str]) -> Vec<(u32, Vec<String>)> {
  (1..)
    .zip(scopes)
    .map(|(ordinal, scope)| (ordinal, vec![(*scope).to_owned()]))
    .collect()
}

fn info(status: Status, scope: [bool; 4], patch: Vec<Option<u64>>) -> Info {
  Info {
    status,
    scope: scope.to_vec(),
    limit: Lim::Unlimited,
    spent: 0,
    deadline: Lim::Unlimited,
    patch,
  }
}

fn leaf(unit: usize) -> Box<Node> {
  Box::new(Node::Leaf(info(
    Status::Running,
    std::array::from_fn(|at| at == unit),
    Vec::new(),
  )))
}

fn split(scope: [bool; 4], left: Box<Node>, right: Box<Node>) -> Node {
  Node::Split {
    info: info(Status::Running, scope, Vec::new()),
    own: vec![false; 4],
    left,
    right,
  }
}

fn wrote(units: &[usize]) -> Vec<Option<u64>> {
  (0..4)
    .map(|unit| units.contains(&unit).then_some(1))
    .collect()
}

#[test]
fn a_batch_of_four_builds_a_balanced_tree_and_integrates_every_scope() {
  let batch = plan(
    room(),
    &[String::new()],
    &[],
    &writers(&["a", "b", "c", "d"]),
    None,
  )
  .expect("plan");
  assert_eq!(
    (
      batch
        .leaves
        .iter()
        .map(|leaf| leaf.path.as_str())
        .collect::<Vec<_>>(),
      crown(&batch).expect("crown").tree,
    ),
    (
      vec!["LL", "LR", "RL", "RR"],
      split(
        [true; 4],
        Box::new(split([true, true, false, false], leaf(0), leaf(1))),
        Box::new(split([false, false, true, true], leaf(2), leaf(3))),
      ),
    )
  );
  let ended = [(1, 0), (2, 1), (3, 2), (4, 3)]
    .into_iter()
    .fold(batch, |batch: Batch, (ordinal, unit)| {
      batch.ended(ordinal, Outcome::Finished, wrote(&[unit]))
    });
  assert_eq!(
    (
      ended.settled(),
      crown(&ended).expect("crown").tree.info().clone()
    ),
    (
      true,
      info(Status::Finished, [true; 4], wrote(&[0, 1, 2, 3]))
    ),
  );
}

#[test]
fn a_write_outside_the_scope_returns_as_a_conflict() {
  let state = json!({
      "settled": true,
      "status": "done",
      "answer": "done",
      "scopedHandback": {
          "taken": ["a/x.rs"],
          "outside": ["c/y.rs"],
          "conflicts": [],
          "patch": [1, null, 1, null],
      },
  });
  let written = tree::written(&state);
  assert_eq!(
    written,
    Written {
      patch: wrote(&[0, 2]),
      conflicts: vec!["c/y.rs".to_owned()],
    }
  );
  let batch = plan(
    room(),
    &[String::new()],
    &[],
    &writers(&["a", "b", "c", "d"]),
    None,
  )
  .expect("plan")
  .ended(1, Outcome::Finished, written.patch_over(4))
  .ended(2, Outcome::Finished, wrote(&[1]))
  .ended(3, Outcome::Failed, Vec::new())
  .ended(4, Outcome::Finished, wrote(&[3]));
  assert_eq!(
    crown(&batch).expect("crown").tree.info().patch,
    wrote(&[0, 1, 3])
  );
}

#[test]
fn an_agent_without_a_scope_is_a_read_only_help_leaf() {
  let options = agent_options(&json!({ "label": "look" }), 1).expect("options");
  assert_eq!(
    (
      options.clone(),
      spawn_kwargs("wf1-1", &options, &Spawn::Help),
      agent_options(&json!({ "scope": [] }), 1),
    ),
    (
      AgentOptions {
        label: "look".to_owned(),
        phase: None,
        schema: None,
        model: None,
        thinking: None,
        access: Access::ReadOnly,
      },
      json!({
          "name": "wf1-1",
          "label": "look",
          "phase": null,
          "model": null,
          "thinking": null,
          "report": "silent",
      }),
      Err(WorkflowOptionError::NoScope),
    )
  );
  assert_eq!(
    WorkflowOptionError::NoScope.to_string(),
    "a writing agent needs its files"
  );
}

#[test]
fn a_writing_leaf_spawns_with_its_place_in_the_batch() {
  let facts = tree::facts(&json!({
      "writeScope": ["crates"],
      "path": "R",
      "depth": 1,
      "remaining": 15,
      "free": { "budget": { "tokens": 1000 } },
      "deadlineMs": null,
  }))
  .expect("facts");
  let batch = plan(
    facts.room.clone(),
    &facts.write_scope,
    &[],
    &writers(&["crates/a", "crates/b"]),
    None,
  )
  .expect("plan");
  let crowned = crown(&batch).expect("crown");
  let right = place(&batch, &crowned, 2).expect("place");
  let options = agent_options(&json!({"scope": ["crates/b"]}), 2).expect("writer");
  let spawn = Spawn::Leaf {
    batch: tree::batch_key("wf1", 1),
    units: 2,
    kwargs: tree::leaf_kwargs(&batch, &right),
  };
  assert_eq!(
    (
      facts.room.limit.map(|limit| limit.amount),
      right,
      spawn_kwargs("wf1-2", &options, &spawn)
    ),
    (
      Some(900),
      LeafPlace {
        path: "R".to_owned(),
        mask: vec![false, true],
        limit: Lim::Value(450),
        deadline: Lim::Unlimited,
      },
      json!({
          "name": "wf1-2",
          "label": "Writer 2 · crates/b",
          "phase": null,
          "model": null,
          "thinking": null,
          "report": "silent",
          "node": {
              "role": "right",
              "path": "RLR",
              "units": ["crates/a", "crates/b"],
              "scope": [false, true],
          },
          "budget": { "tokens": 450 },
      }),
    )
  );
}

#[test]
fn a_batch_is_refused_with_the_rules_text() {
  let running = plan(
    room(),
    &[String::new()],
    &[],
    &writers(&["src/lib.rs"]),
    None,
  )
  .expect("plan");
  let refused = [
    wave(
      &room(),
      &[String::new()],
      &[],
      &writers(&["src", "src/lib.rs"]),
      4,
      None,
    ),
    wave(
      &room(),
      &["crates".to_owned()],
      &[],
      &writers(&["docs"]),
      4,
      None,
    ),
    wave(
      &room(),
      &[String::new()],
      &[&running],
      &writers(&["src"]),
      4,
      None,
    ),
    wave(
      &room(),
      &[String::new()],
      &[],
      &writers(&["../etc"]),
      4,
      None,
    ),
  ]
  .map(|refused| refused.map_err(|refusal| refusal.to_string()));
  assert_eq!(
    refused,
    [
      Err("the writing agents started together must name disjoint files".to_owned()),
      Err("docs lies outside this session's scope (crates)".to_owned()),
      Err("src belongs to a running writing batch of this workflow (agents 1)".to_owned()),
      Err(
        "agent(prompt, opts): scope paths are relative paths inside the workspace, not ../etc"
          .to_owned()
      ),
    ]
  );
  assert_eq!(
    BatchRefusal::NoScope.to_string(),
    "a writing agent needs its files"
  );
}

#[test]
fn an_absolute_scope_path_inside_the_workspace_is_taken_relative() {
  let root = std::path::Path::new("/work/project");
  let batch = plan(
    room(),
    &["src".to_owned()],
    &[],
    &writers(&["/work/project/src/a.rs"]),
    Some(root),
  )
  .expect("an absolute scope path inside the workspace");
  assert_eq!(batch.units, vec!["src/a.rs".to_owned()]);
  assert_eq!(
    plan(
      room(),
      &["src".to_owned()],
      &[],
      &writers(&["/work/other/a.rs"]),
      Some(root),
    )
    .map_err(|refusal| refusal.to_string()),
    Err(
      "agent(prompt, opts): scope paths are relative paths inside the workspace, not /work/other/a.rs"
        .to_owned()
    )
  );
}

#[test]
fn a_deep_session_batches_by_concurrency_not_tree_depth() {
  let deep = Room {
    path: "L".repeat(20),
    ..room()
  };
  let agents = writers(&["a", "b", "c"]);
  let first = match wave(&deep, &[String::new()], &[], &agents, 2, None) {
    Ok(Wave::Batch(batch)) => batch
      .leaves
      .iter()
      .map(|leaf| leaf.ordinal)
      .collect::<Vec<_>>(),
    other => panic!("no first wave: {other:?}"),
  };
  assert_eq!(first, vec![1, 2]);
  let batch = plan(deep, &[String::new()], &[], &agents, None).expect("whole kernel batch");
  assert_eq!(batch.leaves.len(), 3);
}

fn root_facts() -> Facts {
  Facts {
    write_scope: vec![String::new()],
    cwd: None,
    room: room(),
  }
}

fn group(ordinals: std::ops::RangeInclusive<u32>) -> Vec<(AgentRow, Vec<String>)> {
  ordinals
    .map(|ordinal| {
      (
        row(ordinal, &format!("w{ordinal}")),
        vec![format!("d{ordinal}")],
      )
    })
    .collect()
}

fn site<'a>(key: u32, facts: &'a Facts, batches: &'a Batches) -> GroupSite<'a> {
  GroupSite {
    key,
    cache: None,
    facts,
    batches,
    writing: Writing::Running,
    slots: 4,
  }
}

fn started(start: &GroupStart) -> (Vec<u32>, Vec<u32>) {
  match start {
    GroupStart::Wave { batch, deferred } => (
      batch
        .iter()
        .flat_map(|batch| batch.leaves.iter().map(|leaf| leaf.ordinal))
        .collect(),
      deferred.clone(),
    ),
    GroupStart::Refused(reason) => panic!("refused: {reason}"),
  }
}

#[test]
fn a_writing_group_past_the_batch_width_starts_in_waves() {
  let record = run(10, None);
  let none = Batches::default();
  let facts = root_facts();
  let (record, first) = start_group(&record, &site(1, &facts, &none), group(1..=8));
  assert_eq!(started(&first), (vec![1, 2, 3, 4], vec![5, 6, 7, 8]));
  assert_eq!(
    (
      record.spawned(),
      record
        .agents
        .values()
        .map(|row| (row.ordinal, row.status, row.batch))
        .collect::<Vec<_>>(),
    ),
    (
      8,
      (1..=8)
        .map(|ordinal| (
          ordinal,
          WorkflowAgentStatus::Queued,
          (ordinal < 5).then_some(1)
        ))
        .collect(),
    )
  );
  let GroupStart::Wave {
    batch: Some(wave_one),
    ..
  } = first
  else {
    panic!("no first batch");
  };
  let mut holding = Batches::default();
  holding.batches.insert(tree::batch_key("1", 1), wave_one);
  let left = root_facts();
  let (second_record, second) = start_group(&record, &site(5, &left, &holding), group(5..=8));
  assert_eq!(started(&second), (vec![5, 6, 7, 8], Vec::new()));
  assert_eq!(second_record.spawned(), 8);

  let full = Facts {
    room: Room {
      limit: Some(Limit {
        key: "tokens".to_owned(),
        amount: 0,
      }),
      ..room()
    },
    ..root_facts()
  };
  let (waiting, wait) = start_group(&record, &site(5, &full, &holding), group(5..=8));
  assert_eq!(
    (started(&wait), waiting.spawned()),
    ((Vec::new(), vec![5, 6, 7, 8]), 8)
  );
  let idle = GroupSite {
    writing: Writing::Idle,
    ..site(5, &full, &holding)
  };
  let (released, refused) = start_group(&record, &idle, group(5..=8));
  assert_eq!(
    (refused, released.spawned()),
    (
      GroupStart::Refused("the budget has no room for a writing agent".to_owned()),
      4,
    )
  );
}

#[test]
fn a_group_is_refused_whole_before_its_first_wave() {
  let none = Batches::default();
  let facts = root_facts();
  let overlapping = {
    let mut agents = group(1..=6);
    agents[5].1 = vec!["d1/inner".to_owned()];
    agents
  };
  let outside = Facts {
    write_scope: (1..=4).map(|ordinal| format!("d{ordinal}")).collect(),
    ..root_facts()
  };
  let refusals = [
    start_group(&run(10, None), &site(1, &facts, &none), overlapping),
    start_group(&run(10, None), &site(1, &outside, &none), group(1..=6)),
  ]
  .map(|(record, start)| (record.agents.len(), start));
  assert_eq!(
    refusals,
    [
      (
        0,
        GroupStart::Refused(
          "the writing agents started together must name disjoint files".to_owned()
        ),
      ),
      (
        0,
        GroupStart::Refused("d5 lies outside this session's scope (d1, d2, d3, d4)".to_owned()),
      ),
    ]
  );
}

#[test]
fn a_resumed_group_reuses_the_writers_that_finished() {
  let mut earlier = run(10, None);
  for (ordinal, status) in [
    (1, WorkflowAgentStatus::Done),
    (2, WorkflowAgentStatus::Done),
    (3, WorkflowAgentStatus::Cancelled),
    (4, WorkflowAgentStatus::Cancelled),
  ] {
    let mut finished = row(ordinal, &format!("w{ordinal}"));
    finished.status = status;
    finished.batch = Some(1);
    finished.result =
      (status == WorkflowAgentStatus::Done).then(|| json!({ "result": "ok", "conflicts": [] }));
    earlier.agents.insert(ordinal, finished);
  }
  let none = Batches::default();
  let facts = root_facts();
  let resumed = GroupSite {
    cache: Some(&earlier),
    ..site(1, &facts, &none)
  };
  let (record, start) = start_group(&run(10, Some("0")), &resumed, group(1..=4));
  assert_eq!(
    (
      started(&start),
      record.spawned(),
      record
        .agents
        .values()
        .map(|row| (row.ordinal, row.status))
        .collect::<Vec<_>>(),
    ),
    (
      (vec![3, 4], Vec::new()),
      2,
      vec![
        (1, WorkflowAgentStatus::Cached),
        (2, WorkflowAgentStatus::Cached),
        (3, WorkflowAgentStatus::Queued),
        (4, WorkflowAgentStatus::Queued),
      ],
    )
  );
}

#[test]
fn the_report_lists_the_problems_and_the_resume() {
  let mut record = run(10, None);
  record.state = WorkflowRunState::Done;
  let mut finished = row(1, "a");
  finished.status = WorkflowAgentStatus::Done;
  record.agents.insert(1, finished);
  record.push_problem("agent 2 (b) failed: the agent ended failed".to_owned());
  record.push_problem("parallel slot 2: a refused stage".to_owned());
  record.push_problem("agent 2 (b) failed: the agent ended failed".to_owned());
  assert_eq!(
        RunReport::ended("7", &record, "Output:\n[\"x\",null,null]").body,
        "workflow run 7 (t): failed\nProblems (why results are null):\n- agent 2 (b) failed: the agent ended failed\n- parallel slot 2: a refused stage\nA rerun with resume: \"7\" reuses the 1 agents that finished.\nOutput:\n[\"x\",null,null]"
    );
}

#[test]
fn a_single_writing_agent_is_the_batch_root() {
  let batch = plan(room(), &[String::new()], &[], &writers(&["a"]), None).expect("plan");
  let crowned = crown(&batch).expect("crown");
  assert_eq!(
    (
      crowned.tree,
      place(&batch, &crown(&batch).expect("crown"), 1)
    ),
    (
      Node::Leaf(Info {
        status: Status::Running,
        scope: vec![true],
        limit: Lim::Unlimited,
        spent: 0,
        deadline: Lim::Unlimited,
        patch: Vec::new(),
      }),
      Some(LeafPlace {
        path: String::new(),
        mask: vec![true],
        limit: Lim::Unlimited,
        deadline: Lim::Unlimited,
      }),
    )
  );
}

#[test]
fn old_persisted_lifetime_caps_do_not_restrict_resumed_work() {
  let mut saved = serde_json::to_value(run(2, None)).expect("saved run");
  saved["maxAgents"] = json!(1);
  let mut record: RunRecord = serde_json::from_value(saved).expect("old run");
  for ordinal in 1..=32 {
    assert_eq!(
      admit(&mut record, None, row(ordinal, &format!("old {ordinal}"))).0,
      Admission::Run,
    );
    record.agents.get_mut(&ordinal).expect("row").status = WorkflowAgentStatus::Done;
  }
  assert_eq!(record.spawned(), 32);
  assert!(serde_json::to_value(record)
    .expect("new run")
    .get("maxAgents")
    .is_none());
}

#[test]
fn an_oversized_writing_group_queues_without_a_lifetime_refusal() {
  let facts = root_facts();
  let none = Batches::default();
  let (record, start) = start_group(
    &run(3, None),
    &GroupSite {
      slots: 3,
      ..site(1, &facts, &none)
    },
    group(1..=64),
  );
  assert_eq!(started(&start), (vec![1, 2, 3], (4..=64).collect()));
  assert_eq!(record.spawned(), 64);
}

#[test]
fn cached_answers_survive_refusal_and_an_intermediate_resume() {
  let mut original = run(2, None);
  for ordinal in [1, 3] {
    let mut cached = row(ordinal, &format!("w{ordinal}"));
    cached.status = WorkflowAgentStatus::Done;
    cached.result = Some(json!({ "result": ordinal, "conflicts": [] }));
    original.agents.insert(ordinal, cached);
  }
  let none = Batches::default();
  let outside = Facts {
    write_scope: vec!["d1".to_owned()],
    ..root_facts()
  };
  let (intermediate, start) = start_group(
    &run(2, Some("original")),
    &GroupSite {
      cache: Some(&original),
      ..site(1, &outside, &none)
    },
    group(1..=3),
  );
  assert!(matches!(start, GroupStart::Refused(_)));
  assert_eq!(intermediate.reusable(), 2);
  assert!(!intermediate.agents.contains_key(&2));
  let facts = root_facts();
  let (resumed, start) = start_group(
    &run(2, Some("intermediate")),
    &GroupSite {
      cache: Some(&intermediate),
      ..site(1, &facts, &none)
    },
    group(1..=3),
  );
  assert_eq!(started(&start), (vec![2], Vec::new()));
  assert_eq!(resumed.agents[&1].result, original.agents[&1].result);
  assert_eq!(resumed.agents[&3].result, original.agents[&3].result);
  assert_eq!(resumed.spawned(), 1);
}

#[test]
fn successful_null_survives_storage_and_resume_without_becoming_a_failure() {
  let mut record = run(2, None);
  let mut null = row(1, "null");
  null.status = WorkflowAgentStatus::Done;
  null.result = Some(json!(null));
  record.agents.insert(1, null);
  let encoded = serde_json::to_value(&record).expect("store null");
  let mut restored: RunRecord = serde_json::from_value(encoded).expect("restore null");
  assert_eq!(restored.agents[&1].result, Some(json!(null)));
  restored.finish(WorkflowRunState::Done);
  assert_eq!(restored.state, WorkflowRunState::Done);
  assert_eq!(
    RunReport::ended("1", &restored, "null").status,
    eukhe_types::job::CellStatus::Ok
  );
  let mut resumed = run(2, Some("1"));
  let (action, cached) = admit(&mut resumed, Some(&record), row(1, "null"));
  assert_eq!(action, Admission::Answer);
  assert_eq!(cached.result, Some(json!(null)));
}

#[test]
fn agent_failures_and_recorded_problems_cannot_finish_successfully() {
  for status in [WorkflowAgentStatus::Failed, WorkflowAgentStatus::Cancelled] {
    let mut record = run(2, None);
    let mut failed = row(1, "failed");
    failed.status = status;
    record.agents.insert(1, failed);
    record.finish(WorkflowRunState::Done);
    assert!(matches!(record.state, WorkflowRunState::Failed { .. }));
    assert_eq!(
      RunReport::ended("1", &record, "partial").status,
      eukhe_types::job::CellStatus::Error
    );
  }
  let mut record = run(2, None);
  record.push_problem("caught parallel rejection".to_owned());
  record.finish(WorkflowRunState::Done);
  assert!(matches!(record.state, WorkflowRunState::Failed { .. }));
}

#[test]
fn fractional_budgets_use_ledger_precision_and_spawn_in_original_units() {
  for (key, supplied, ledger, allotted) in [
    ("cost_usd", json!(0.125_678), 113_111, json!(0.113_111)),
    ("time_s", json!(0.125), 113, json!(0.113)),
    ("tokens", json!(125), 113, json!(113)),
    ("tool_calls", json!(125), 113, json!(113)),
    ("requests", json!(125), 113, json!(113)),
  ] {
    let facts = tree::facts(&json!({
      "writeScope": ["src"],
      "path": "LR",
      "free": { "budget": { key: supplied } },
      "deadlineMs": null,
    }))
    .expect("fractional facts");
    assert_eq!(facts.room.limit.as_ref().expect("limit").amount, ledger);
    let batch = plan(
      facts.room,
      &facts.write_scope,
      &[],
      &writers(&["src"]),
      None,
    )
    .expect("budgeted leaf");
    let leaf = place(&batch, &crown(&batch).expect("crown"), 1).expect("leaf");
    assert_eq!(
      tree::leaf_kwargs(&batch, &leaf)["budget"],
      json!({ key: allotted })
    );
  }
}

#[test]
fn old_batch_limits_are_normalized_once_without_changing_allocation() {
  let old: Limit =
    serde_json::from_value(json!({ "key": "cost_usd", "amount": 2 })).expect("legacy dollars");
  assert_eq!(old.amount, 2_000_000);
  let saved = serde_json::to_value(&old).expect("ledger limit");
  assert_eq!(
    saved,
    json!({ "key": "cost_usd", "ledgerAmount": 2_000_000 })
  );
  assert_eq!(
    serde_json::from_value::<Limit>(saved).expect("restored ledger limit"),
    old
  );
}

#[test]
fn legacy_room_quotas_do_not_limit_a_large_deep_batch() {
  let room: Room = serde_json::from_value(json!({
    "path": "LR".repeat(12),
    "depth": 3,
    "allowance": 1,
  }))
  .expect("legacy room");
  let agents: Vec<_> = (1..=64)
    .map(|ordinal| (ordinal, vec![format!("d{ordinal}")]))
    .collect();
  let batch = plan(room, &[String::new()], &[], &agents, None).expect("actual shape fits");
  let crowned = crown(&batch).expect("actual shape");
  assert!(batch
    .leaves
    .iter()
    .all(|leaf| place(&batch, &crowned, leaf.ordinal).is_some()));
  assert_eq!(batch.leaves.len(), 64);
}

#[test]
fn reader_settlement_can_release_budget_for_a_deferred_writer() {
  let mut record = run(2, None);
  let mut reader = row(99, "read");
  reader.status = WorkflowAgentStatus::Running;
  record.agents.insert(99, reader);
  let held = Facts {
    room: Room {
      limit: Some(Limit {
        key: "tokens".to_owned(),
        amount: 0,
      }),
      ..room()
    },
    ..root_facts()
  };
  let none = Batches::default();
  let (mut queued, start) = start_group(&record, &site(1, &held, &none), group(1..=1));
  assert_eq!(started(&start), (Vec::new(), vec![1]));
  queued.agents.get_mut(&99).expect("reader").status = WorkflowAgentStatus::Done;
  let free = Facts {
    room: Room {
      limit: Some(Limit {
        key: "tokens".to_owned(),
        amount: 90,
      }),
      ..room()
    },
    ..root_facts()
  };
  let (_, start) = start_group(
    &queued,
    &GroupSite {
      writing: Writing::Idle,
      ..site(1, &free, &none)
    },
    group(1..=1),
  );
  assert_eq!(started(&start), (vec![1], Vec::new()));
}

#[test]
fn malformed_budget_facts_are_not_an_unlimited_allotment() {
  for budget in [
    json!({ "cost_usd": "0.5" }),
    json!({ "cost_usd": -0.5 }),
    json!({ "tokens": 0.5 }),
    json!({ "unknown": 1 }),
    json!({ "tokens": 1, "requests": 1 }),
  ] {
    assert!(tree::facts(&json!({
      "writeScope": [""],
      "path": "",
      "free": { "budget": budget },
    }))
    .is_err());
  }
}

mod throughput {
  use std::collections::BTreeMap;
  use std::sync::Arc;
  use std::time::{Duration, Instant};

  use eukhe_ai::providers::faux_script::{create_faux_script_models, parse_faux_script};
  use eukhe_bend::rules::agent_tree::Patch;
  use eukhe_chord::context::BACKGROUND_CONTEXT;
  use eukhe_durable::harness::types::InputSubmissionDraft;
  use eukhe_durable::harness::ConversationEntryQuery;
  use eukhe_types::budget::RunKind;
  use eukhe_types::input_origin::ChildFailure;
  use eukhe_types::pi_ai::{Message, StreamFailureKind, UserContent};
  use eukhe_types::workflow::{WorkflowAgentStatus, WorkflowRunState, WorkflowSize};
  use serde_json::json;
  use tokio::sync::watch;

  use super::super::{read_runs, run_task_id};
  use crate::orchestration::child_workspace::ScopedHandback;
  use crate::orchestration::children::{
    HandbackChecks, NoRlmChildren, RlmChildCancelRequest, RlmChildCheckRequest,
    RlmChildCommandRequest, RlmChildDeleteRequest, RlmChildHandbackRequest, RlmChildListing,
    RlmChildObservation, RlmChildOutcome, RlmChildPauseRequest, RlmChildPromptRequest,
    RlmChildSession, RlmChildSpawnRequest, RlmChildWaitRequest, RlmHostFuture, RlmRenameRequest,
    RlmSubagentHost,
  };
  use crate::session::cvar_agent::CvarAgent;
  use crate::session::{
    classify_session_command, execute_session_command, open_session, ModelRequest, PromptConfig,
    SessionConfig, SessionHost, SessionRole, SessionStorage, StoredWork,
  };

  const SCRIPT: &str = r"export const meta = { name: 'squares', description: 'Square inputs', phases: [] };
const results = await parallel(Array.from({ length: 12 }, (_, i) =>
  () => agent(`Square ${i + 1}`, { label: `item ${i + 1}` })));
return JSON.stringify(results);";

  #[derive(Default, Debug)]
  struct Load {
    pending: BTreeMap<String, u32>,
    started: usize,
    peak_outstanding: usize,
    serving: usize,
    peak_service: usize,
  }

  struct Provider {
    gate: Option<usize>,
    load: watch::Sender<Load>,
  }

  impl RlmSubagentHost for Provider {
    fn spawn(&self, request: RlmChildSpawnRequest) -> RlmHostFuture<'_, RlmChildSession> {
      Box::pin(async move {
        Ok(RlmChildSession {
          active_session_id: request.child.session_id.clone(),
          session_id: request.child.session_id,
          session_name: request.name,
          session_dir: "/children".to_owned(),
          model: "faux/faux-1".to_owned(),
        })
      })
    }

    fn prompt(&self, request: RlmChildPromptRequest) -> RlmHostFuture<'_, ()> {
      Box::pin(async move {
        let (_, number) = request.prompt.rsplit_once("Square ").expect("square task");
        let number = number.trim().parse::<u32>()?;
        self.load.send_modify(|load| {
          assert!(load.pending.insert(request.session_id, number).is_none());
          load.started += 1;
          load.peak_outstanding = load.peak_outstanding.max(load.pending.len());
        });
        Ok(())
      })
    }

    fn wait_settled(&self, request: RlmChildWaitRequest) -> RlmHostFuture<'_, RlmChildObservation> {
      Box::pin(async move {
        if let Some(width) = self.gate {
          self
            .load
            .subscribe()
            .wait_for(|load| load.started >= width)
            .await?;
        }
        let n = self.load.borrow().pending[&request.session_id];
        self.load.send_modify(|load| {
          load.serving += 1;
          load.peak_service = load.peak_service.max(load.serving);
        });
        tokio::time::sleep(Duration::from_millis(if n == 1 { 150 } else { 100 })).await;
        self.load.send_modify(|load| {
          load.serving -= 1;
          assert_eq!(load.pending.remove(&request.session_id), Some(n));
        });
        let state = if matches!(n, 3 | 11) {
          RlmChildOutcome::Failed {
            failure: ChildFailure::Provider {
              kind: StreamFailureKind::Refusal,
            },
            error: format!("refused input {n}"),
            progress: None,
            paused: false,
            acceptance: None,
            items: None,
          }
        } else {
          RlmChildOutcome::Answered {
            answer: Some((n * n).to_string()),
            answer_preview: None,
            progress: None,
            paused: false,
            acceptance: None,
            items: None,
          }
        };
        Ok(RlmChildObservation { state, usage: None })
      })
    }

    fn cancel(&self, request: RlmChildCancelRequest) -> RlmHostFuture<'_, ()> {
      NoRlmChildren.cancel(request)
    }

    fn stop(&self, request: RlmChildCancelRequest) -> RlmHostFuture<'_, ()> {
      NoRlmChildren.stop(request)
    }

    fn delete(&self, request: RlmChildDeleteRequest) -> RlmHostFuture<'_, ()> {
      NoRlmChildren.delete(request)
    }

    fn list(&self) -> RlmHostFuture<'_, Vec<RlmChildListing>> {
      NoRlmChildren.list()
    }

    fn rename(&self, request: RlmRenameRequest) -> RlmHostFuture<'_, ()> {
      NoRlmChildren.rename(request)
    }

    fn hand_back(
      &self,
      request: RlmChildHandbackRequest,
    ) -> RlmHostFuture<'_, Option<ScopedHandback>> {
      NoRlmChildren.hand_back(request)
    }

    fn check(&self, request: RlmChildCheckRequest) -> RlmHostFuture<'_, Option<HandbackChecks>> {
      NoRlmChildren.check(request)
    }

    fn close(&self, request: RlmChildHandbackRequest) -> RlmHostFuture<'_, ()> {
      NoRlmChildren.close(request)
    }

    fn measure(&self, request: RlmChildHandbackRequest) -> RlmHostFuture<'_, Option<Patch>> {
      NoRlmChildren.measure(request)
    }

    fn pause(&self, request: RlmChildPauseRequest) -> RlmHostFuture<'_, ()> {
      NoRlmChildren.pause(request)
    }

    fn session_command(&self, request: RlmChildCommandRequest) -> RlmHostFuture<'_, ()> {
      NoRlmChildren.session_command(request)
    }
  }

  fn config(dir: &std::path::Path, provider: Provider) -> anyhow::Result<SessionConfig> {
    let agent_dir = dir.join("agent");
    let cwd = dir.join("project");
    std::fs::create_dir(&agent_dir)?;
    std::fs::create_dir(&cwd)?;
    let responses = json!({"responses": [
      {"content": [{"type":"toolCall", "name":"workflow", "arguments":{"script": SCRIPT}}]},
      "started", "received"
    ]});
    let (models, _) = create_faux_script_models(parse_faux_script(&responses.to_string())?);
    Ok(SessionConfig {
      agent_dir,
      cwd,
      session_id: "0192a000-0000-7000-8000-0000000000c1".to_owned(),
      storage: SessionStorage::Memory,
      role: SessionRole::default(),
      cvar_agent: CvarAgent::Root,
      model: Some(ModelRequest {
        provider: Some("faux".to_owned()),
        pattern: "faux-1".to_owned(),
      }),
      models: Some(models),
      children: Some(Arc::new(provider)),
      prompt: PromptConfig::default(),
      host: SessionHost::Resident,
      stored_work: StoredWork::Resume,
      run_kind: RunKind::Interactive,
      thinking: None,
      memory: None,
      summary_delta: None,
      mcp: None,
      now: None,
      admission: None,
      admission_state: None,
      cron: None,
      extra_host_handlers: None,
      late_agent_message: None,
      progress_note: None,
      job_settled: None,
      editor_permission: None,
      ran_effect_relay: None,
      run_report: None,
      prewarm_kernel: false,
      kernel_python: None,
      #[cfg(feature = "desktop")]
      desktop: crate::execution::computer::DesktopPort::System,
    })
  }

  enum Trial {
    Gated,
    Timed,
  }

  async fn trial(width: usize, mode: Trial) -> anyhow::Result<()> {
    let cx = &BACKGROUND_CONTEXT;
    let dir = tempfile::tempdir()?;
    let load = watch::Sender::new(Load::default());
    let gate = match mode {
      Trial::Gated => Some(width),
      Trial::Timed => None,
    };
    let config = config(
      dir.path(),
      Provider {
        gate,
        load: load.clone(),
      },
    )?;
    let session = open_session(config, cx).await?;
    let root = session.main();
    for text in [format!("/swarm size {width}"), "/swarm on".to_owned()] {
      let command = classify_session_command(&text).expect("swarm session command");
      if let Some(error) = execute_session_command(&session, &root, &command, cx)
        .await
        .error
      {
        return Err(error.into());
      }
    }

    let start = gate.is_none().then(Instant::now);
    root
      .submit(InputSubmissionDraft::new("square 1 to 12"), cx)
      .await?
      .wait(cx)
      .await?;
    let harness = session.harness();
    let runs = read_runs(harness, root.id(), cx).await?;
    assert_eq!(runs.runs.len(), 1);
    let (id, run) = runs.runs.first().expect("one workflow");
    assert_eq!(run.size, WorkflowSize::Large);
    assert_eq!(run.concurrency as usize, width);
    tokio::time::timeout(
      Duration::from_secs(30),
      harness.wait_for_task(run_task_id(id)?, cx),
    )
    .await
    .unwrap_or_else(|_| panic!("stalled width {width}: {:?}", load.borrow()))?;
    let elapsed = start.map(|start| start.elapsed());
    let runs = read_runs(harness, root.id(), cx).await?;
    let run = &runs.runs[id];
    let entries = root
      .entries(ConversationEntryQuery::default(), 100, None, cx)
      .await?;
    session.close(cx).await?;

    let load = load.borrow();
    assert_eq!(load.started, 12);
    if gate.is_some() {
      assert_eq!(load.peak_outstanding, width);
    } else {
      assert!(load.peak_outstanding <= width);
    }
    assert_eq!(load.serving, 0);
    assert!((1..=load.peak_outstanding).contains(&load.peak_service));
    assert!(load.pending.is_empty());
    assert!(matches!(run.state, WorkflowRunState::Failed { .. }));
    assert_eq!(run.agents.len(), 12);
    let expected = json!(["1", "4", null, "16", "25", "36", "49", "64", "81", "100", null, "144"]);
    for (n, row) in &run.agents {
      if matches!(n, 3 | 11) {
        assert_eq!(row.status, WorkflowAgentStatus::Failed);
        assert!(row.result.is_none());
      } else {
        assert_eq!(row.status, WorkflowAgentStatus::Done);
        assert_eq!(row.result.as_ref(), expected.get((*n - 1) as usize));
      }
    }
    let reports: Vec<_> = entries
      .items
      .iter()
      .filter_map(|entry| {
        let Message::User(message) = entry.model.as_ref()?.first()? else {
          return None;
        };
        let UserContent::Text(text) = &message.content else {
          return None;
        };
        text
          .starts_with("[job-settled job:workflow-")
          .then_some(text)
      })
      .collect();
    assert_eq!(reports.len(), 1);
    let report = reports[0];
    assert!(report.contains("status:error]"), "{report}");
    assert!(report.contains("refused input 3"), "{report}");
    assert!(report.contains("refused input 11"), "{report}");
    assert!(report.contains(&expected.to_string()), "{report}");
    if let Some(elapsed) = elapsed {
      eprintln!(
        "width={width} peak_outstanding={} peak_service={} tasks={} elapsed={elapsed:?}",
        load.peak_outstanding, load.peak_service, load.started
      );
    }
    Ok(())
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn swarm_toggle_composes_with_inline_autonomous_and_research_tasks() -> anyhow::Result<()> {
    let plain = "square 1 to 12";
    swarm_tasks(&[
      ("/autonomous on square 1 to 12", "/autonomous off", plain),
      ("/autoresearch square 1 to 12", "/autoresearch off", plain),
    ])
    .await
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn slash_args_verbatim_submits_literal_budget_tasks_for_both_aliases() -> anyhow::Result<()>
  {
    let literal = "--max-turns=7\t\"平方  1–12\"\n  keep\u{2003}this  \r\n";
    let short = format!("/auto on\u{2003}\t--\n\u{a0}{literal}");
    let long = format!("/autonomous on\n\u{3000}--\t\r\n{literal}");
    swarm_tasks(&[
      (&short, "/auto off", literal),
      (&long, "/autonomous off", literal),
    ])
    .await
  }

  async fn swarm_tasks(cases: &[(&str, &str, &str)]) -> anyhow::Result<()> {
    let cx = &BACKGROUND_CONTEXT;
    for &(task, stop, expected) in cases {
      let dir = tempfile::tempdir()?;
      let load = watch::Sender::new(Load::default());
      let provider = Provider {
        gate: Some(3),
        load: load.clone(),
      };
      let session = open_session(config(dir.path(), provider)?, cx).await?;
      let root = session.main();
      let harness = session.harness();
      for (text, width) in [
        ("/swarm size 3", None),
        ("/swarm on", Some(3)),
        ("/swarm status", Some(3)),
        ("/swarm off", None),
        ("/swarm on", Some(3)),
        (task, Some(3)),
      ] {
        let command =
          classify_session_command(text).ok_or_else(|| anyhow::anyhow!("unknown {text}"))?;
        if let Some(error) = execute_session_command(&session, &root, &command, cx)
          .await
          .error
        {
          return Err(error.into());
        }
        let mode = super::super::swarm::state(harness, root.id(), cx).await?;
        assert_eq!(mode.width(), width, "{text}");
      }
      let mut observer = load.subscribe();
      drop(
        tokio::time::timeout(
          Duration::from_secs(10),
          observer.wait_for(|state| state.started >= 3),
        )
        .await??,
      );
      for text in ["/swarm off", stop] {
        let command =
          classify_session_command(text).ok_or_else(|| anyhow::anyhow!("unknown {text}"))?;
        if let Some(error) = execute_session_command(&session, &root, &command, cx)
          .await
          .error
        {
          return Err(error.into());
        }
      }
      assert_eq!(
        super::super::swarm::state(harness, root.id(), cx)
          .await?
          .width(),
        None
      );
      let runs = read_runs(harness, root.id(), cx).await?;
      assert_eq!(runs.runs.len(), 1);
      let (id, run) = runs
        .runs
        .first()
        .ok_or_else(|| anyhow::anyhow!("no run for {task}"))?;
      assert_eq!(run.concurrency, 3);
      harness.wait_for_task(run_task_id(id)?, cx).await?;
      let entries = root
        .entries(ConversationEntryQuery::default(), 100, None, cx)
        .await?;
      let goals = entries.items.iter().flat_map(|entry| entry.model.iter().flatten()).filter(|message| {
        matches!(message, Message::User(message) if matches!(&message.content, UserContent::Text(text) if text == expected))
      }).count();
      assert_eq!(goals, 1, "{task}");
      session.close(cx).await?;
      assert_eq!(load.borrow().started, 12);
      assert_eq!(load.borrow().peak_outstanding, 3);
      eprintln!("{task}: one goal, 12 jobs, width 3 retained after /swarm off");
    }
    Ok(())
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn swarm_width_fills_slots_and_preserves_order_and_failures() -> anyhow::Result<()> {
    for width in [1, 3, 10, 12] {
      trial(width, Trial::Gated).await?;
    }
    for order in [[1, 3, 10, 12], [12, 10, 3, 1], [3, 12, 1, 10]] {
      for width in order {
        trial(width, Trial::Timed).await?;
      }
    }
    Ok(())
  }
}
