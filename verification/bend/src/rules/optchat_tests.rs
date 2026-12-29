use super::{Batch, Demand, LastBatch, Node, Planner, Sizes};

fn node(l: u32, i: u64) -> Node {
  Node { l, i }
}

/// The compiled core is reached: an open with a missed batch, each
/// event and query (the rule itself is pinned by `laws/optchat.bend`).
#[test]
fn the_planner_runs_in_the_core() {
  let sizes = Sizes {
    placeholder: 10,
    ceiling: 40,
    floor: 20,
    compaction_ceiling: 30,
    compaction_floor: 10,
    jobs: 2,
  };
  let leaves = [node(0, 0), node(0, 1), node(0, 2)];
  let (mut planner, missed) = Planner::open(
    sizes,
    3,
    leaves.iter().map(|leaf| (*leaf, 5)),
    leaves.iter().copied(),
    LastBatch::Missed,
  );
  assert_eq!(
    missed,
    Some(Batch {
      merged: Vec::new(),
      view: leaves.to_vec(),
      shrinking: false
    })
  );
  assert_eq!(planner.message(), None);
  assert_eq!(
    planner.candidates(Demand::Background, 4),
    [node(0, 3), node(1, 0)]
  );
  assert_eq!(planner.candidates(Demand::Turn, 4), [node(0, 3)]);
  // Under a mark of 3 nothing past message 2 starts; under 0, nothing.
  assert_eq!(planner.candidates(Demand::Background, 3), [node(1, 0)]);
  assert_eq!(planner.candidates(Demand::Turn, 0), []);
  planner.started(node(1, 0));
  assert_eq!(planner.busy_count(), 1);
  assert_eq!(planner.hold(), [node(1, 0)]);
  assert_eq!(planner.busy_count(), 0);
  planner.started(node(0, 3));
  planner.freed(node(0, 3));
  planner.built(node(1, 0), 9);
  planner.built(node(0, 3), 5);
  assert_eq!(
    planner.context(node(1, 1)),
    [node(0, 0), node(0, 1), node(0, 2), node(0, 3)]
  );
  assert_eq!(planner.message(), None);
}
