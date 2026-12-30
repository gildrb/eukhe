use super::*;

fn put(id: u64, parent: u64, value: u64) -> TreeRecord<u64> {
  TreeRecord::Do(TreeOp::Put {
    id: NodeId(id),
    parent: NodeId(parent),
    value,
  })
}

/// The live tree follows the core's answers through the real stepper,
/// and equal values share one index: a node put again with its
/// earlier value is the same node to a rewind plan.
#[test]
fn the_live_tree_follows_the_core() {
  let mut journal = Journal::new();
  let mut applied: Vec<Applied> = [
    put(1, 0, 10),
    put(2, 1, 20),
    put(3, 2, 30),
    put(4, 9, 40),
    put(2, 1, 21),
    put(2, 1, 20),
  ]
  .into_iter()
  .map(|record| journal.push(record))
  .collect();
  let same = journal.rewind_plan(2);
  applied.push(journal.push(TreeRecord::Do(TreeOp::Del { id: NodeId(2) })));
  applied.push(journal.push(TreeRecord::Rewind(vec![
    TreeOp::Del { id: NodeId(1) },
    TreeOp::Put {
      id: NodeId(5),
      parent: NodeId(0),
      value: 50,
    },
  ])));
  let rows = |tree: &SessionTree<u64>| -> Vec<(u64, u64, u64)> {
    tree
      .iter()
      .map(|(id, node)| (id.0, node.parent.0, node.value))
      .collect()
  };
  assert_eq!(
    (
      applied,
      same,
      rows(journal.tree()),
      rows(&journal.snapshot_at(3)),
      journal.rewind_plan(3),
      rows(&journal.snapshot_at(usize::MAX)),
    ),
    (
      vec![
        Applied::Accepted,
        Applied::Accepted,
        Applied::Accepted,
        Applied::Rejected,
        Applied::Accepted,
        Applied::Accepted,
        Applied::Accepted,
        Applied::Accepted,
      ],
      vec![RewindEffect::Stop(NodeId(3))],
      vec![(5, 0, 50)],
      vec![(1, 0, 10), (2, 1, 20), (3, 2, 30)],
      vec![
        RewindEffect::Stop(NodeId(5)),
        RewindEffect::Start(NodeId(1)),
        RewindEffect::Start(NodeId(2)),
        RewindEffect::Start(NodeId(3)),
      ],
      vec![(5, 0, 50)],
    )
  );
}
