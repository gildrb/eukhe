use eukhe_bend::rules::agent_tree::{Crown, CrownEvent, Dir, Info, Lim, Node, Refusal, Status};
use eukhe_types::budget::{BudgetAmounts, BudgetDimension, BudgetLimits, BudgetReport};
use eukhe_types::daemon::agent_tree::{TreePlace, TreeRole};

use super::plan::{bounds, child_allowances, child_limits, hold, mask, refine, rest, size};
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
fn local_bounds_allowances_and_hold() {
  assert_eq!(
    [
      bounds(0, 15, 0, Lim::Unlimited),
      bounds(2, 7, 4, Lim::Value(10)),
      bounds(4, 1, 0, Lim::Unlimited),
    ],
    [
      eukhe_bend::rules::agent_tree::Bounds {
        max_depth: 3,
        max_nodes: 15,
        margin: 0,
      },
      eukhe_bend::rules::agent_tree::Bounds {
        max_depth: 1,
        max_nodes: 3,
        margin: 120_000,
      },
      eukhe_bend::rules::agent_tree::Bounds {
        max_depth: 0,
        max_nodes: 1,
        margin: 0,
      },
    ]
  );
  assert_eq!(
    [
      child_allowances(15, 1),
      child_allowances(15, 2),
      child_allowances(7, 1),
      child_allowances(3, 1),
    ],
    [(7, 7), (7, 6), (3, 3), (1, 1)]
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
fn a_split_of_the_root_halves_its_allowance_and_budget() -> Result<(), eukhe_chord::json::JsonError>
{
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
        allowance: 7,
        limit: Lim::Value(450),
        deadline: Lim::Unlimited,
      },
      right: Half {
        scope: units(&["src/b"]),
        mask: vec![false, false, false, true],
        allowance: 7,
        limit: Lim::Value(450),
        deadline: Lim::Unlimited,
      },
    }
  );
  assert_eq!(
    (after.units.clone(), after.given, size(after.crown())),
    (units(&["src", "docs", "src/a", "src/b"]), 12, 3)
  );
  // No room left for a help leaf: the allowance went to the children.
  assert_eq!(after.help(10).map(|_| ()), Err(Refusal::TooMany));
  Ok(())
}

#[test]
fn a_split_is_refused_with_its_first_failing_check() {
  let local = root(Lim::Value(1000));
  let (split_once, _) = local.split(&split(&["src"], &["docs"]), 0).unwrap();
  let deep = Local::open(
    &TreePlace {
      role: TreeRole::Left,
      scope: units(&["src"]),
      path: "LLL".to_owned(),
      allowance: 3,
      deadline: None,
    },
    Lim::Unlimited,
    None,
  );
  let small = Local::open(
    &TreePlace {
      allowance: 2,
      ..root_place()
    },
    Lim::Unlimited,
    None,
  );
  let refusals = [
    local.split(&split(&["src"], &["src/a"]), 0).map(|_| ()),
    local.split(&split(&["src"], &["elsewhere"]), 0).map(|_| ()),
    split_once.split(&split(&["src"], &["docs"]), 0).map(|_| ()),
    deep.split(&split(&["src/a"], &["src/b"]), 0).map(|_| ()),
    small.split(&split(&["a"], &["b"]), 0).map(|_| ()),
    local.split(&split(&["src"], &["docs"]), 2000).map(|_| ()),
  ];
  assert_eq!(
    refusals,
    [
      Err(Refusal::BadScopes),
      Err(Refusal::BadScopes),
      Err(Refusal::NotLeaf),
      Err(Refusal::TooDeep),
      Err(Refusal::TooMany),
      Err(Refusal::NoBudget),
    ]
  );
  assert_eq!(
    refusals.map(|refusal| refusal.unwrap_err().text()),
    [
      "own, left and right must split the node's scope exactly, each half non-empty",
      "own, left and right must split the node's scope exactly, each half non-empty",
      "the node has already split",
      "the agent tree is at its depth bound",
      "the agent tree is at its node bound",
      "not enough budget left",
    ]
  );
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
fn nodes_lent_out_count_until_they_come_back() {
  let local = root(Lim::Unlimited);
  let lent = local.lend("run:1", 10).unwrap();
  assert_eq!(
    (
      lent.remaining(),
      lent.lend("run:1", 10).unwrap() == lent,
      lent.lend("run:2", 5).map(|_| ()),
      lent.take_back("run:1").remaining(),
    ),
    (4, true, Err(Refusal::TooMany), 14)
  );
}

#[test]
fn completed_helpers_retain_history_without_consuming_capacity() {
  let local = finish_helpers(root(Lim::Value(1000)), 20, 3);
  assert_eq!(local.allowance, 15);
  assert_eq!(local.crown().helps.len(), 20);
  assert_eq!(local.helps, (100..120).collect::<Vec<_>>());
  assert!(local
    .crown()
    .helps
    .iter()
    .all(|help| help.status == Status::Finished && help.spent == 3));
  assert_eq!(
    (size(local.crown()), local.remaining(), local.free()),
    (1, 14, Lim::Value(940))
  );
  assert_eq!(local.bounds().max_nodes, 35);

  let (helped, index) = local.help(10).unwrap();
  assert_eq!(index, 20);
  assert_eq!(
    (size(helped.crown()), helped.remaining(), helped.free()),
    (2, 13, Lim::Value(930))
  );
  assert_eq!(&helped.crown().helps[..20], local.crown().helps.as_slice());
  assert_eq!(helped.crown().helps[index].status, Status::Running);
}

#[test]
fn concurrent_helpers_still_reach_the_live_node_bound() {
  let mut local = root(Lim::Value(1000));
  for expected in 0..14 {
    let (helped, index) = local.help(10).unwrap();
    assert_eq!(index, expected);
    local = helped;
  }
  assert_eq!(local.help(10).map(|_| ()), Err(Refusal::TooMany));
  assert_eq!(
    local.split(&split(&["src"], &["docs"]), 0).map(|_| ()),
    Err(Refusal::TooMany)
  );

  // One helper stays running while its terminal siblings return capacity.
  for index in 1..14 {
    local = local.settle(Slot::Help { index }, 1, &End::Finished(Vec::new()));
  }
  assert_eq!(local.crown().helps[0].status, Status::Running);
  assert_eq!(
    (size(local.crown()), local.remaining(), local.free()),
    (2, 13, Lim::Value(977))
  );
  assert_eq!(local.bounds().max_nodes, 28);
  for expected in 14..27 {
    let (helped, index) = local.help(10).unwrap();
    assert_eq!(index, expected);
    local = helped;
  }
  assert_eq!((size(local.crown()), local.remaining()), (15, 0));
  assert_eq!(local.help(10).map(|_| ()), Err(Refusal::TooMany));
  assert_eq!(local.lend("overflow", 1), Err(Refusal::TooMany));
}

#[test]
fn failed_and_cancelled_helpers_release_capacity() {
  for end in [End::Failed(Vec::new()), End::Cancelled] {
    let mut local = root(Lim::Value(1000));
    for _ in 0..14 {
      local = local.help(10).unwrap().0;
    }
    let settled = local.settle(Slot::Help { index: 0 }, 3, &end);
    assert_eq!(settled.crown().helps.len(), 14);
    assert_eq!(settled.crown().helps[0].status, Status::Failed);
    assert_eq!(settled.crown().helps[0].spent, 3);
    assert_eq!(
      (size(settled.crown()), settled.remaining(), settled.free()),
      (14, 1, Lim::Value(867))
    );
    assert_eq!(settled.bounds().max_nodes, 16);
    let (helped, index) = settled.help(10).unwrap();
    assert_eq!(index, 14);
    assert_eq!((size(helped.crown()), helped.remaining()), (15, 0));
    assert_eq!(helped.help(10).map(|_| ()), Err(Refusal::TooMany));
  }
}

#[test]
fn ticking_cancelled_helpers_returns_capacity_and_retains_spend() {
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
  assert_eq!(
    (size(late.crown()), late.remaining(), late.free()),
    (1, 14, Lim::Value(997))
  );
  assert_eq!(late.bounds().max_nodes, 16);
  assert_eq!(
    late.settle(Slot::Help { index }, 10, &End::Finished(Vec::new())),
    late
  );
  assert_eq!(late.help(10).unwrap().1, 1);
}

#[test]
fn terminal_history_with_lends_and_split_preserves_allowances() {
  let local = finish_helpers(root(Lim::Value(1000)), 16, 1);
  let (helped, index) = local.help(10).unwrap();
  assert_eq!(index, 16);
  let lent = helped.lend("batch", 4).unwrap();
  assert_eq!(
    (lent.given, size(lent.crown()), lent.remaining()),
    (4, 2, 9)
  );
  assert_eq!(lent.bounds().max_nodes, 27);
  let (after, halves) = lent.split(&split(&["src"], &["docs"]), 0).unwrap();
  assert_eq!((halves.left.allowance, halves.right.allowance), (5, 4));
  assert_eq!(
    (
      after.allowance,
      after.given,
      size(after.crown()),
      after.remaining()
    ),
    (15, 11, 4, 0)
  );
  assert_eq!(after.bounds().max_nodes, 20);
  assert_eq!(after.crown().helps, helped.crown().helps);
  assert_eq!(after.help(1).map(|_| ()), Err(Refusal::TooMany));
  assert_eq!(after.lend("overflow", 1), Err(Refusal::TooMany));
  assert_eq!(after.lend("batch", 4).unwrap(), after);

  // Structural writer nodes still count after they settle.
  let settled = after.settle(Slot::Side { dir: Dir::Left }, 0, &End::Finished(Vec::new()));
  assert_eq!((size(settled.crown()), settled.remaining()), (4, 0));
  let mut returned = settled.take_back("batch");
  assert_eq!((returned.given, returned.remaining()), (7, 4));
  assert_eq!(returned.bounds().max_nodes, 24);
  assert_eq!(returned.take_back("batch"), returned);
  for expected in 17..21 {
    let (next, index) = returned.help(1).unwrap();
    assert_eq!(index, expected);
    returned = next;
  }
  assert_eq!((size(returned.crown()), returned.remaining()), (8, 0));
  assert_eq!(returned.help(1).map(|_| ()), Err(Refusal::TooMany));
}

#[test]
fn reopened_helper_history_and_duplicate_settlement_preserve_state(
) -> Result<(), eukhe_chord::json::JsonError> {
  let local = finish_helpers(root(Lim::Value(1000)), 16, 2);
  let (mut helped, index) = local.help(20).unwrap();
  helped.helps.push(999);
  let lent = helped.lend("batch", 4).unwrap();
  let stored = super::to_json(&lent)?;
  let reopened = super::from_json::<Local>(&stored)?;
  assert_eq!(reopened, lent);
  assert_eq!(
    (
      reopened.remaining(),
      reopened.free(),
      reopened.bounds().max_nodes
    ),
    (9, Lim::Value(948), 27)
  );

  let settled = reopened.settle(Slot::Help { index }, 7, &End::Finished(Vec::new()));
  assert_eq!(
    (
      settled.remaining(),
      settled.free(),
      settled.bounds().max_nodes
    ),
    (10, Lim::Value(961), 28)
  );
  assert_eq!(settled.crown().helps[index].spent, 7);
  assert_eq!(
    settled.settle(Slot::Help { index }, 20, &End::Failed(Vec::new())),
    settled
  );
  assert_eq!(
    settled.settle(Slot::Help { index: 0 }, 10, &End::Cancelled),
    settled
  );
  let (fresh, fresh_index) = settled.help(10).unwrap();
  assert_eq!(fresh_index, 17);
  assert_eq!(fresh.helps, settled.helps);
  assert_eq!(
    fresh.settle(Slot::Help { index }, 100, &End::Cancelled),
    fresh
  );
  let stored = super::to_json(&fresh)?;
  assert_eq!(super::from_json::<Local>(&stored)?, fresh);
  assert_eq!(fresh.take_back("batch").remaining(), 13);
  Ok(())
}
