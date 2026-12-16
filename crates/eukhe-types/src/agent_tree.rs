//! The agent tree shared by the compiled rules and the session's version 1 document.

use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

/// An amount or a deadline: none, or a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "value")]
pub enum Lim {
    Unlimited,
    Value(u64),
}

/// A node's life: running, or settled one of three ways.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Running,
    Finished,
    Failed,
    Cancelled,
}

impl Status {
    #[must_use]
    pub fn is_running(self) -> bool {
        matches!(self, Status::Running)
    }
}

/// A step from a split to one of its children.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Dir {
    Left,
    Right,
}

/// A mask over the units: `true` = owned.
pub type Scope = Vec<bool>;

/// Per unit: `Some(v)` = the unit's new version `v`, `None` = untouched.
pub type Patch = Vec<Option<u64>>;

/// What every node carries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub status: Status,
    pub scope: Scope,
    pub limit: Lim,
    pub spent: u64,
    pub deadline: Lim,
    /// A leaf: its work; a split: its own work and integration fixes.
    pub patch: Patch,
}

/// A node of the tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Node {
    #[serde(with = "leaf")]
    Leaf(Info),
    Split {
        info: Info,
        /// The part of the scope the split keeps for itself.
        own: Scope,
        left: Box<Node>,
        right: Box<Node>,
    },
}

// The document nests a leaf's fields under `info`, just like a split's.
mod leaf {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    struct Leaf<T> {
        info: T,
    }

    pub(super) fn serialize<S: Serializer>(
        info: &super::Info,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        Leaf { info }.serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<super::Info, D::Error> {
        Leaf::<super::Info>::deserialize(deserializer).map(|leaf| leaf.info)
    }
}

impl Node {
    /// The root: a running leaf over `scope`, nothing spent.
    #[must_use]
    pub fn root(scope: Scope, limit: Lim, deadline: Lim) -> Node {
        Node::Leaf(Info {
            status: Status::Running,
            scope,
            limit,
            spent: 0,
            deadline,
            patch: Vec::new(),
        })
    }

    #[must_use]
    pub fn info(&self) -> &Info {
        match self {
            Node::Leaf(info) | Node::Split { info, .. } => info,
        }
    }

    /// The node at `path`, if any.
    #[must_use]
    pub fn at(&self, path: &[Dir]) -> Option<&Node> {
        match (path.split_first(), self) {
            (None, node) => Some(node),
            (Some(_), Node::Leaf(_)) => None,
            (Some((Dir::Left, rest)), Node::Split { left, .. }) => left.at(rest),
            (Some((Dir::Right, rest)), Node::Split { right, .. }) => right.at(rest),
        }
    }
}

/// A read-only help leaf of a node: no write scope; it counts in the node
/// bound, takes its limit from the node's free and is cancelled with the
/// node's subtree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Help {
    /// The path of the node the leaf helps.
    pub at: Vec<Dir>,
    pub status: Status,
    pub limit: Lim,
    pub spent: u64,
    pub deadline: Lim,
}

/// The tree of writers and every help leaf admitted, in order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Crown {
    pub tree: Node,
    pub helps: Vec<Help>,
}

impl Crown {
    /// The root alone: a running leaf over `scope`, no help leaf.
    #[must_use]
    pub fn root(scope: Scope, limit: Lim, deadline: Lim) -> Crown {
        Crown {
            tree: Node::root(scope, limit, deadline),
            helps: Vec::new(),
        }
    }
}
