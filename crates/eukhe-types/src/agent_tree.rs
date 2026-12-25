use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "value")]
pub enum Lim {
  Unlimited,
  Value(u64),
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Dir {
  Left,
  Right,
}

pub type Scope = Vec<bool>;

pub type Patch = Vec<Option<u64>>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
  pub status: Status,
  pub scope: Scope,
  pub limit: Lim,
  pub spent: u64,
  pub deadline: Lim,
  pub patch: Patch,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Node {
  #[serde(with = "leaf")]
  Leaf(Info),
  Split {
    info: Info,
    own: Scope,
    left: Box<Node>,
    right: Box<Node>,
  },
}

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
    {
      let (Node::Leaf(info) | Node::Split { info, .. }) = self;
      info
    }
  }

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Help {
  pub at: Vec<Dir>,
  pub status: Status,
  pub limit: Lim,
  pub spent: u64,
  pub deadline: Lim,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Crown {
  pub tree: Node,
  pub helps: Vec<Help>,
}

impl Crown {
  #[must_use]
  pub fn root(scope: Scope, limit: Lim, deadline: Lim) -> Crown {
    Crown {
      tree: Node::root(scope, limit, deadline),
      helps: Vec::new(),
    }
  }
}
