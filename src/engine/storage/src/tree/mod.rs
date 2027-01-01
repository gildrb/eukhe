mod journal;
mod state;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use journal::Journal;
pub use state::{CursorAhead, StateError, StateKey, StateKind, StateNode, StateTree, TreeHistory};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeId(pub u64);

impl NodeId {
  pub const ROOT: Self = Self(0);
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node<V> {
  pub parent: NodeId,
  pub value: V,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum TreeOp<V> {
  Put {
    id: NodeId,
    parent: NodeId,
    value: V,
  },
  Del {
    id: NodeId,
  },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "record", content = "body", rename_all = "snake_case")]
pub enum TreeRecord<V> {
  Do(TreeOp<V>),
  Rewind(Vec<TreeOp<V>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
  Accepted,
  Rejected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RewindEffect {
  Start(NodeId),
  Stop(NodeId),
  Restore(NodeId),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionTree<V> {
  nodes: BTreeMap<NodeId, Node<V>>,
}

impl<V> Default for SessionTree<V> {
  fn default() -> Self {
    Self {
      nodes: BTreeMap::new(),
    }
  }
}

impl<V> SessionTree<V> {
  #[must_use]
  pub fn get(&self, id: NodeId) -> Option<&Node<V>> {
    self.nodes.get(&id)
  }

  #[must_use]
  pub fn contains(&self, id: NodeId) -> bool {
    self.nodes.contains_key(&id)
  }

  pub fn children(&self, id: NodeId) -> impl Iterator<Item = (NodeId, &Node<V>)> {
    self.iter().filter(move |(_, node)| node.parent == id)
  }

  pub fn iter(&self) -> impl Iterator<Item = (NodeId, &Node<V>)> {
    self.nodes.iter().map(|(id, node)| (*id, node))
  }

  #[must_use]
  pub fn len(&self) -> usize {
    self.nodes.len()
  }

  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.nodes.is_empty()
  }

  fn insert(&mut self, id: NodeId, node: Node<V>) {
    self.nodes.insert(id, node);
  }

  fn remove(&mut self, id: NodeId) {
    self.nodes.remove(&id);
  }
}
