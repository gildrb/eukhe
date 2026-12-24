use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Mutex, PoisonError};

use eukhe_bend::wire::{read_reply, Reader, WireError, Writer};
use eukhe_bend::{expect_core, Entry, Stepper};

use super::{Applied, Node, NodeId, RewindEffect, SessionTree, TreeOp, TreeRecord};

const HALVES: u32 = 47;

#[derive(Debug)]
struct Values<V> {
  list: Vec<V>,
  index: HashMap<V, u64>,
}

impl<V: Clone + Eq + Hash> Values<V> {
  fn index(&mut self, value: &V) -> u64 {
    if let Some(index) = self.index.get(value) {
      return *index;
    }
    let index = self.list.len() as u64;
    self.list.push(value.clone());
    self.index.insert(value.clone(), index);
    index
  }

  fn get(&self, index: u64) -> Option<&V> {
    usize::try_from(index).ok().and_then(|at| self.list.get(at))
  }

  fn write_op(&mut self, ask: &mut Writer, op: &TreeOp<V>) {
    match op {
      TreeOp::Put { id, parent, value } => {
        let value = self.index(value);
        ask.tag(0).nat(id.0).nat(parent.0).nat(value);
      }
      TreeOp::Del { id } => {
        ask.tag(1).nat(id.0);
      }
    }
  }
}

enum Taken {
  Kept,
  Took,
  Cut(Vec<NodeId>),
}

#[derive(Debug)]
pub struct Journal<V> {
  records: Vec<TreeRecord<V>>,
  tree: SessionTree<V>,
  values: Values<V>,
  core: Mutex<Stepper>,
}

impl<V: Clone + Eq + Hash> Default for Journal<V> {
  fn default() -> Self {
    Self::new()
  }
}

impl<V: Clone + Eq + Hash> Journal<V> {
  /// # Panics
  #[must_use]
  pub fn new() -> Self {
    let opened = Stepper::open_with(
      Entry::Tree,
      |halves| {
        halves.count(HALVES as usize);
        for depth in (0..HALVES).rev() {
          halves.nat(1 << depth);
        }
      },
      |_| Ok(()),
    );
    let (core, ()) = expect_core(Entry::Tree, opened);
    Self {
      records: Vec::new(),
      tree: SessionTree::default(),
      values: Values {
        list: Vec::new(),
        index: HashMap::new(),
      },
      core: Mutex::new(core),
    }
  }

  /// # Panics
  pub fn push(&mut self, record: TreeRecord<V>) -> Applied {
    let mut ask = Writer::new();
    ask.tag(0);
    match &record {
      TreeRecord::Do(op) => {
        ask.tag(0);
        self.values.write_op(&mut ask, op);
      }
      TreeRecord::Rewind(ops) => {
        ask.tag(1).count(ops.len());
        for op in ops {
          self.values.write_op(&mut ask, op);
        }
      }
    }
    let core = self.core.get_mut().unwrap_or_else(PoisonError::into_inner);
    let input = expect_core(Entry::Tree, ask.finish());
    let reply = expect_core(Entry::Tree, core.step(&input));
    let taken = read_reply(&reply, |reader| read_taken(reader, reply.len()));
    let applied = match expect_core(Entry::Tree, taken) {
      Taken::Kept => Applied::Rejected,
      Taken::Took => {
        match &record {
          TreeRecord::Do(op) => take(&mut self.tree, op),
          TreeRecord::Rewind(ops) => {
            for op in ops {
              take(&mut self.tree, op);
            }
          }
        }
        Applied::Accepted
      }
      Taken::Cut(ids) => {
        for id in ids {
          self.tree.remove(id);
        }
        Applied::Accepted
      }
    };
    self.records.push(record);
    applied
  }

  #[must_use]
  pub fn tree(&self) -> &SessionTree<V> {
    &self.tree
  }

  #[must_use]
  pub fn records(&self) -> &[TreeRecord<V>] {
    &self.records
  }

  /// # Panics
  #[must_use]
  pub fn snapshot_at(&self, n: usize) -> SessionTree<V> {
    let reply = self.ask(2, n);
    expect_core(
      Entry::Tree,
      read_reply(&reply, |reader| self.read_nodes(reader)),
    )
  }

  /// # Panics
  #[must_use]
  pub fn rewind_plan(&self, n: usize) -> Vec<RewindEffect> {
    let reply = self.ask(1, n);
    expect_core(
      Entry::Tree,
      read_reply(&reply, |reader| read_plan(reader, reply.len())),
    )
  }

  fn ask(&self, tag: u32, n: usize) -> String {
    let n = n.min(self.records.len()) as u64;
    let input = expect_core(Entry::Tree, Writer::new().tag(tag).nat(n).finish());
    let mut core = self.core.lock().unwrap_or_else(PoisonError::into_inner);
    expect_core(Entry::Tree, core.step(&input))
  }

  fn read_nodes(&self, reader: &mut Reader<'_>) -> Result<SessionTree<V>, WireError> {
    expect_tag(reader, 4, "a snapshot")?;
    let mut tree = SessionTree::default();
    for _ in 0..reader.count()? {
      let id = NodeId(reader.nat()?);
      let parent = NodeId(reader.nat()?);
      let value = self.values.get(reader.nat()?).ok_or(WireError::Malformed {
        at: 0,
        expected: "a snapshot of the values the journal gave the core",
      })?;
      tree.insert(
        id,
        Node {
          parent,
          value: value.clone(),
        },
      );
    }
    Ok(tree)
  }
}

fn expect_tag(reader: &mut Reader<'_>, tag: u32, expected: &'static str) -> Result<(), WireError> {
  if reader.tag()? == tag {
    Ok(())
  } else {
    Err(WireError::Malformed { at: 0, expected })
  }
}

fn read_taken(reader: &mut Reader<'_>, frame_len: usize) -> Result<Taken, WireError> {
  let tag = reader.tag_of(3, "the answer to a record")?;
  let taken = if tag == 0 {
    Taken::Kept
  } else if tag == 1 {
    Taken::Took
  } else {
    let count = reader.count()?;
    let mut ids = Vec::with_capacity(count.min(frame_len));
    for _ in 0..count {
      ids.push(NodeId(reader.nat()?));
    }
    Taken::Cut(ids)
  };
  Ok(taken)
}

fn read_plan(reader: &mut Reader<'_>, frame_len: usize) -> Result<Vec<RewindEffect>, WireError> {
  expect_tag(reader, 3, "a rewind plan")?;
  let count = reader.count()?;
  let mut effects = Vec::with_capacity(count.min(frame_len));
  for _ in 0..count {
    let tag = reader.tag_of(3, "a rewind effect")?;
    let id = NodeId(reader.nat()?);
    effects.push(if tag == 0 {
      RewindEffect::Start(id)
    } else if tag == 1 {
      RewindEffect::Stop(id)
    } else {
      RewindEffect::Restore(id)
    });
  }
  Ok(effects)
}

fn take<V: Clone>(tree: &mut SessionTree<V>, op: &TreeOp<V>) {
  match op {
    TreeOp::Put { id, parent, value } => tree.insert(
      *id,
      Node {
        parent: *parent,
        value: value.clone(),
      },
    ),
    TreeOp::Del { id } => tree.remove(*id),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn put(id: u64, parent: u64, value: u64) -> TreeRecord<u64> {
    TreeRecord::Do(TreeOp::Put {
      id: NodeId(id),
      parent: NodeId(parent),
      value,
    })
  }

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
}
