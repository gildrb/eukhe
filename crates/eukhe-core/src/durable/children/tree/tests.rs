use eukhe_bend::rules::agent_tree::{Crown, CrownEvent, Dir, Info, Lim, Node, Refusal, Status};
use eukhe_types::budget::{BudgetAmounts, BudgetDimension, BudgetLimits, BudgetReport};
use eukhe_types::daemon::agent_tree::{TreePlace, TreeRole};

use super::plan::{bounds, child_limits, hold, mask, refine, rest};
use super::{root_place, End, Half, Halves, Local, Slot, SplitRequest};

fn units(paths: &[&str]) -> Vec<String> {
  paths.iter().map(|path| (*path).to_owned()).collect()
}

fn leaf(scope: Vec<bool>, patch: Vec<Option<u64>>) -> Node {
  Node::Leaf(Info {
    status: Status::Running,
    scope,
    limit: Lim::Unlimited,
    spent: 0,
    deadline: Lim::Unlimited,
    patch,
  })
}

#[test]
fn a_new_unit_copies_the_enclosing_units_column() {
  let crown = Crown {
    tree: Node::Split {
      info: Info {
        status: Status::Running,
        scope: vec![true, true],
        limit: Lim::Unlimited,
        spent: 0,
        deadline: Lim::Unlimited,
        patch: vec![None, Some(1)],
      },
      own: vec![true, false],
      left: Box::new(leaf(vec![false, true], Vec::new())),
      right: Box::new(leaf(vec![false, false], Vec::new())),
    },
    helps: Vec::new(),
  };
  let (refined, refined_units) = refine(crown, units(&["", "src"]), "src/a");
  assert_eq!(
    (refined, refined_units),
    (
      Crown {
        tree: Node::Split {
          info: Info {
            status: Status::Running,
            scope: vec![true, true, true],
            limit: Lim::Unlimited,
            spent: 0,
            deadline: Lim::Unlimited,
            patch: vec![None, Some(1), None],
          },
          own: vec![true, false, false],
          left: Box::new(leaf(vec![false, true, true], Vec::new())),
          right: Box::new(leaf(vec![false, false, false], Vec::new())),
        },
        helps: Vec::new(),
      },
      units(&["", "src", "src/a"]),
    )
  );
}

#[test]
fn a_unit_already_there_and_a_path_outside_every_unit() {
  let crown = Crown::root(vec![true], Lim::Unlimited, Lim::Unlimited);
  assert_eq!(
    [
      refine(crown.clone(), units(&["src"]), "src"),
      refine(crown.clone(), units(&["src"]), "docs"),
    ],
    [
      (crown, units(&["src"])),
      (
        Crown::root(vec![true, false], Lim::Unlimited, Lim::Unlimited),
        units(&["src", "docs"]),
      ),
    ]
  );
}

#[test]
fn a_mask_holds_the_units_inside_the_paths() {
  let all = units(&["", "src", "src/a", "src/ab", "docs"]);
  assert_eq!(
    [
      mask(&all, &units(&["src"])),
      mask(&all, &units(&["src/a", "docs"])),
      mask(&all, &units(&[""])),
    ],
    [
      vec![false, true, true, true, false],
      vec![false, false, true, false, true],
      vec![true; 5],
    ]
  );
  assert_eq!(
    rest(
      &[true, true, true],
      &[true, false, false],
      &[false, true, false]
    ),
    vec![false, false, true]
  );
}

#[test]
fn structural_bounds_and_budget_hold_follow_the_request() {
  let crown = Crown::root(vec![true], Lim::Unlimited, Lim::Value(1_000_000));
  assert_eq!(
    bounds(
      &crown,
      &CrownEvent::Help {
        at: Vec::new(),
        amount: 10
      }
    ),
    eukhe_bend::rules::agent_tree::Bounds {
      max_depth: 0,
      max_nodes: 2,
      margin: 120_000,
    }
  );
  assert_eq!(
    [
      hold(Lim::Unlimited, 50),
      hold(Lim::Value(1000), 20),
      hold(Lim::Value(1000), 80),
    ],
    [0, 100, 160]
  );
}

#[test]
fn a_childs_carve_takes_the_same_share_of_every_limited_dimension() {
  let report = BudgetReport {
    limits: BudgetLimits {
      cost_micros: Some(2_000_000),
      tokens: Some(100_000),
      time_ms: Some(600_000),
      ..BudgetLimits::default()
    },
    free: BudgetAmounts {
      cost_micros: 1_000_000,
      tokens: 50_000,
      time_ms: 300_000,
      ..BudgetAmounts::default()
    },
    ..BudgetReport::default()
  };
  assert_eq!(
    child_limits(&report, BudgetDimension::Cost, 400_000, Some(200_000)),
    BudgetLimits {
      cost_micros: Some(400_000),
      tokens: Some(20_000),
      time_ms: Some(200_000),
      ..BudgetLimits::default()
    }
  );
}

fn root(limit: Lim) -> Local {
  let place = TreePlace {
    scope: units(&["src", "docs"]),
    ..root_place()
  };
  Local::open(&place, limit, Some(BudgetDimension::Tokens))
}

fn finish_helpers(mut local: Local, count: usize, spent: u64) -> Local {
  for _ in 0..count {
    let (mut helped, index) = local.help(10).unwrap();
    helped.helps.push(100 + u64::try_from(index).unwrap());
    local = helped.settle(Slot::Help { index }, spent, &End::Finished(Vec::new()));
  }
  local
}

fn split(left: &[&str], right: &[&str]) -> SplitRequest {
  SplitRequest {
    left: units(left),
    right: units(right),
    own: None,
    hold: None,
  }
}

#[test]
fn a_split_halves_its_budget() -> Result<(), eukhe_chord::json::JsonError> {
  let (after, halves) = root(Lim::Value(1000))
    .split(&split(&["src/a"], &["src/b"]), 50)
    .unwrap();
  let stored = super::to_json(&after)?;
  assert_eq!(super::from_json::<Local>(&stored)?, after);
  assert_eq!(
    halves,
    Halves {
      left: Half {
        scope: units(&["src/a"]),
        mask: vec![false, false, true, false],
        limit: Lim::Value(450),
        deadline: Lim::Unlimited,
      },
      right: Half {
        scope: units(&["src/b"]),
        mask: vec![false, false, false, true],
        limit: Lim::Value(450),
        deadline: Lim::Unlimited,
      },
    }
  );
  assert_eq!(after.units, units(&["src", "docs", "src/a", "src/b"]));
  assert_eq!(after.help(10).unwrap().0.free(), Lim::Value(90));
  Ok(())
}

#[test]
fn a_split_is_refused_with_its_first_failing_check() {
  let local = root(Lim::Value(1000));
  let (split_once, _) = local.split(&split(&["src"], &["docs"]), 0).unwrap();
  let refusals = [
    local.split(&split(&["src"], &["src/a"]), 0).map(|_| ()),
    local.split(&split(&["src"], &["elsewhere"]), 0).map(|_| ()),
    split_once.split(&split(&["src"], &["docs"]), 0).map(|_| ()),
    local.split(&split(&["src"], &["docs"]), 2000).map(|_| ()),
  ];
  assert_eq!(
    refusals,
    [
      Err(Refusal::BadScopes),
      Err(Refusal::BadScopes),
      Err(Refusal::NotLeaf),
      Err(Refusal::NoBudget),
    ]
  );
  assert_eq!(local.free(), Lim::Value(1000));
}

#[test]
fn a_settled_child_returns_what_it_left() {
  let local = root(Lim::Value(1000));
  let (after, _) = local.split(&split(&["src"], &["docs"]), 100).unwrap();
  // The default hold is two worst requests (200): both halves hold
  // their limits (400 each), 200 stays free.
  assert_eq!(after.free(), Lim::Value(200));
  let finished = after.settle(
    Slot::Side { dir: Dir::Left },
    200,
    &End::Finished(vec![None, None, Some(1), None]),
  );
  // The left child spent 200 of its 400: the other 200 come back.
  assert_eq!(finished.free(), Lim::Value(400));
  // A child the tree already settled stays as it is.
  assert_eq!(
    finished.settle(Slot::Side { dir: Dir::Left }, 300, &End::Cancelled),
    finished
  );
}

#[test]
fn a_failed_child_runs_again_once() {
  let (after, _) = root(Lim::Unlimited)
    .split(&split(&["src"], &["docs"]), 0)
    .unwrap();
  let failed = after.settle(Slot::Side { dir: Dir::Right }, 0, &End::Failed(Vec::new()));
  let redone = failed.redo(Dir::Right, 0).unwrap();
  assert_eq!(
    redone
      .crown()
      .tree
      .at(&[Dir::Right])
      .map(|node| node.info().status),
    Some(Status::Running)
  );
  let failed_again = redone.settle(Slot::Side { dir: Dir::Right }, 0, &End::Failed(Vec::new()));
  assert_eq!(
    failed_again.redo(Dir::Right, 0).map(|_| ()),
    Err(Refusal::NotRedoable)
  );
}

#[test]
fn a_tick_cancels_the_children_past_their_deadline() {
  let place = TreePlace {
    deadline: Some(1_000_000),
    ..root_place()
  };
  let local = Local::open(&place, Lim::Unlimited, None);
  let (mut after, halves) = local.split(&split(&["a"], &["b"]), 0).unwrap();
  after.left = Some(11);
  after.right = Some(12);
  let (on_time, none) = after.tick(500_000);
  let (late, cancelled) = after.tick(999_000);
  assert_eq!(
    (halves.left.deadline, on_time == after, none, cancelled),
    (Lim::Value(880_000), true, Vec::<u64>::new(), vec![11, 12])
  );
  assert_eq!(
    late
      .crown()
      .tree
      .at(&[Dir::Left])
      .map(|node| node.info().status),
    Some(Status::Cancelled)
  );
}

#[test]
fn concurrent_helpers_and_nested_writers_exceed_former_quotas() {
  let mut local = root(Lim::Value(1000));
  for expected in 0..32 {
    let (next, index) = local.help(10).unwrap();
    assert_eq!(index, expected);
    local = next;
  }
  assert_eq!(local.free(), Lim::Value(680));
  let (split_root, _) = local.split(&split(&["src"], &["docs"]), 0).unwrap();
  assert_eq!(split_root.crown().helps, local.crown().helps);

  let mut place = TreePlace {
    scope: units(&["src"]),
    ..root_place()
  };
  for depth in 0..8 {
    let local = Local::open(&place, Lim::Unlimited, None);
    let left = format!("{}/a", place.scope[0]);
    let right = format!("{}/b", place.scope[0]);
    let (_, halves) = local.split(&split(&[&left], &[&right]), 0).unwrap();
    place = TreePlace {
      role: TreeRole::Left,
      scope: halves.left.scope,
      path: format!("{}L", place.path),
      deadline: Local::deadline_of(halves.left.deadline),
    };
    assert_eq!(place.path.len(), depth + 1);
  }
}

#[test]
fn completed_helpers_retain_history_and_spend() {
  let local = finish_helpers(root(Lim::Value(1000)), 32, 3);
  assert_eq!(local.helps, (100..132).collect::<Vec<_>>());
  assert!(local
    .crown()
    .helps
    .iter()
    .all(|help| { help.status == Status::Finished && help.spent == 3 }));
  assert_eq!(local.free(), Lim::Value(904));
  let (helped, index) = local.help(10).unwrap();
  assert_eq!(index, 32);
  assert_eq!(helped.free(), Lim::Value(894));
  assert_eq!(&helped.crown().helps[..32], local.crown().helps.as_slice());
}

#[test]
fn failed_and_cancelled_helpers_return_only_unspent_budget() {
  for end in [End::Failed(Vec::new()), End::Cancelled] {
    let mut local = root(Lim::Value(1000));
    for _ in 0..32 {
      local = local.help(10).unwrap().0;
    }
    let settled = local.settle(Slot::Help { index: 0 }, 3, &end);
    assert_eq!(settled.crown().helps[0].status, Status::Failed);
    assert_eq!(settled.crown().helps[0].spent, 3);
    assert_eq!(settled.free(), Lim::Value(687));
    assert_eq!(settled.help(10).unwrap().1, 32);
  }
}

#[test]
fn helper_budget_refusal_rolls_back_without_losing_history() {
  let local = finish_helpers(root(Lim::Value(100)), 20, 2);
  assert_eq!(local.help(61), Err(Refusal::NoBudget));
  assert_eq!(local.free(), Lim::Value(60));
  let (after, index) = local.help(60).unwrap();
  assert_eq!(index, 20);
  assert_eq!(&after.crown().helps[..20], local.crown().helps.as_slice());
  assert_eq!(after.free(), Lim::Value(0));
}

#[test]
fn ticking_cancelled_helpers_retains_spend_and_task_identity() {
  let place = TreePlace {
    deadline: Some(1_000_000),
    ..root_place()
  };
  let (mut local, index) = Local::open(&place, Lim::Value(1000), None)
    .help(10)
    .unwrap();
  local.helps.push(11);
  let charged = local
    .step(&CrownEvent::HelpSpend { index, amount: 3 })
    .unwrap();
  let (on_time, none) = charged.tick(500_000);
  assert_eq!((on_time, none), (charged.clone(), Vec::<u64>::new()));
  let (late, cancelled) = charged.tick(999_000);
  assert_eq!(cancelled, vec![11]);
  assert_eq!(late.crown().tree.info().status, Status::Running);
  assert_eq!(late.crown().helps[index].status, Status::Cancelled);
  assert_eq!(late.crown().helps[index].spent, 3);
  assert_eq!(late.free(), Lim::Value(997));
  assert_eq!(
    late.settle(Slot::Help { index }, 10, &End::Finished(Vec::new())),
    late
  );
  assert_eq!(late.help(10).unwrap().1, 1);
}

#[test]
fn old_durable_quotas_do_not_restrict_reopened_work() {
  let local = finish_helpers(root(Lim::Value(1000)), 20, 2);
  let mut stored = serde_json::to_value(&local).unwrap();
  let fields = stored.as_object_mut().unwrap();
  fields.insert("depth".to_owned(), serde_json::json!(3));
  fields.insert("allowance".to_owned(), serde_json::json!(1));
  fields.insert("given".to_owned(), serde_json::json!(15));
  fields.insert("lent".to_owned(), serde_json::json!({ "old-batch": 14 }));
  let reopened: Local = serde_json::from_value(stored).unwrap();
  assert_eq!(reopened, local);
  let (helped, index) = reopened.help(20).unwrap();
  assert_eq!(index, 20);
  let settled = helped.settle(Slot::Help { index }, 7, &End::Finished(Vec::new()));
  assert_eq!(settled.free(), Lim::Value(953));
  assert_eq!(
    settled.settle(Slot::Help { index }, 20, &End::Failed(Vec::new())),
    settled
  );
  let (after, _) = settled.split(&split(&["src"], &["docs"]), 0).unwrap();
  let stored = super::to_json(&after).unwrap();
  assert_eq!(super::from_json::<Local>(&stored).unwrap(), after);
}
