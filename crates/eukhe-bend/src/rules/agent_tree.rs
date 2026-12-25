use crate::wire::{Reader, WireError, Writer, NAT_MAX};
use crate::Entry;

pub use eukhe_types::agent_tree::{Crown, Dir, Help, Info, Lim, Node, Patch, Scope, Status};

/// The configured bounds: depth, node count, and the time a child's
/// deadline keeps before its parent's (for the parent to integrate).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
  pub max_depth: u64,
  pub max_nodes: u64,
  pub margin: u64,
}

/// An event, addressed by the path from the root to its node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
  Split {
    at: Vec<Dir>,
    own: Scope,
    left: Scope,
    right: Scope,
    hold: u64,
  },
  Spend {
    at: Vec<Dir>,
    amount: u64,
  },
  Finish {
    at: Vec<Dir>,
    patch: Patch,
  },
  Fail {
    at: Vec<Dir>,
    patch: Patch,
  },
  Cancel {
    at: Vec<Dir>,
  },
  Redo {
    at: Vec<Dir>,
    side: Dir,
    extra: u64,
  },
  Tick {
    now: u64,
  },
}

/// Why the core refused an event: its first failing check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
  NoNode,
  NotRunning,
  NotLeaf,
  TooDeep,
  TooMany,
  BadScopes,
  NoBudget,
  Unsettled,
  NotRedoable,
}

impl Refusal {
  /// The text a refused tool call shows.
  #[must_use]
  pub fn text(self) -> &'static str {
    match self {
      Refusal::NoNode => "no such node in the agent tree",
      Refusal::NotRunning => "the node has settled",
      Refusal::NotLeaf => "the node has already split",
      Refusal::TooDeep => "the agent tree is at its depth bound",
      Refusal::TooMany => "the agent tree is at its node bound",
      Refusal::BadScopes => {
        "own, left and right must split the node's scope exactly, each half non-empty"
      }
      Refusal::NoBudget => "not enough budget left",
      Refusal::Unsettled => "a child is still running",
      Refusal::NotRedoable => "only a failed or cancelled leaf child can run again",
    }
  }
}

/// What a node sees when it picks its next action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
  /// A user message waits.
  pub message: bool,
  /// Children's results arrived and not yet integrated.
  pub arrived: u64,
  /// Work is left in the node's own scope.
  pub own_work: bool,
}

/// A node's next action, first that applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
  ReadMessage,
  Integrate,
  WorkOwn,
  Wait,
}

/// An event of the crown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CrownEvent {
  /// An event of the tree of writers.
  Tree(Event),
  /// The running node at `at` asks a help leaf with limit `amount`.
  Help { at: Vec<Dir>, amount: u64 },
  /// Help leaf `index` spends `amount`.
  HelpSpend { index: usize, amount: u64 },
  /// Help leaf `index` settles: finished or failed.
  HelpEnd { index: usize, outcome: HelpOutcome },
}

/// How a help leaf settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelpOutcome {
  Finished,
  Failed,
}

/// A child's patch integrated into its parent's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overlay {
  /// The parent's patch with the child's writes inside its scope.
  pub patch: Patch,
  /// The units the child wrote outside its scope (never applied).
  pub conflicts: Scope,
}

/// The decision on `event`: the new crown, or the refusal (the crown stays).
///
/// # Errors
///
/// The refusal: why the event cannot happen on this crown.
pub fn step(bounds: Bounds, crown: &Crown, event: &CrownEvent) -> Result<Crown, Refusal> {
  let mut request = Writer::new();
  request
    .tag(0)
    .nat(bounds.max_depth)
    .nat(bounds.max_nodes)
    .nat(bounds.margin);
  put_crown(&mut request, crown);
  put_crown_event(&mut request, event);
  Entry::AgentTree.evaluate(&mut request, |reader| {
    Ok(if let 0 = reader.tag_of(2, "an agent tree step")? {
      Ok(get_crown(reader)?)
    } else {
      Err(get_refusal(reader)?)
    })
  })
}

/// The child's patch `child` integrated into `cur` by the child's `scope`.
#[must_use]
pub fn overlay(cur: &[Option<u64>], child: &[Option<u64>], scope: &[bool]) -> Overlay {
  let mut request = Writer::new();
  request.tag(1);
  put_patch(&mut request, cur);
  put_patch(&mut request, child);
  put_scope(&mut request, scope);
  Entry::AgentTree.evaluate(&mut request, |reader| {
    Ok(Overlay {
      patch: get_patch(reader)?,
      conflicts: get_scope(reader)?,
    })
  })
}

/// The node's next action.
#[must_use]
pub fn next(view: View) -> Action {
  let mut request = Writer::new();
  request
    .tag(2)
    .bool(view.message)
    .nat(view.arrived.min(NAT_MAX))
    .bool(view.own_work);
  Entry::AgentTree.evaluate(&mut request, |reader| {
    reader.choice(
      "an agent tree action",
      &[
        Action::ReadMessage,
        Action::Integrate,
        Action::WorkOwn,
        Action::Wait,
      ],
    )
  })
}

/// What the node at `at` may still spend or give (help leaves' charges
/// counted); `None` when no node is there.
#[must_use]
pub fn free(crown: &Crown, at: &[Dir]) -> Option<Lim> {
  let mut request = Writer::new();
  request.tag(3);
  put_crown(&mut request, crown);
  put_path(&mut request, at);
  Entry::AgentTree.evaluate(&mut request, |reader| reader.optional(get_lim))
}

// Encoders: numbers past the wire's largest Nat saturate (a limit, a
// spend or a time that large is out of reach either way).

fn put_lim(w: &mut Writer, lim: Lim) {
  match lim {
    Lim::Unlimited => w.tag(0),
    Lim::Value(n) => w.tag(1).nat(n.min(NAT_MAX)),
  };
}

fn put_status(w: &mut Writer, status: Status) {
  w.tag(status as u32);
}

fn put_dir(w: &mut Writer, dir: Dir) {
  w.tag(dir as u32);
}

fn put_path(w: &mut Writer, path: &[Dir]) {
  w.list(path, |w, dir| {
    put_dir(w, *dir);
  });
}

fn put_scope(w: &mut Writer, scope: &[bool]) {
  w.list(scope, |w, unit| {
    w.bool(*unit);
  });
}

fn put_patch(w: &mut Writer, patch: &[Option<u64>]) {
  w.list(patch, |w, unit| {
    w.optional(*unit, |w, v| w.nat(v.min(NAT_MAX)));
  });
}

fn put_info(w: &mut Writer, info: &Info) {
  put_status(w, info.status);
  put_scope(w, &info.scope);
  put_lim(w, info.limit);
  w.nat(info.spent.min(NAT_MAX));
  put_lim(w, info.deadline);
  put_patch(w, &info.patch);
}

fn put_node(w: &mut Writer, node: &Node) {
  match node {
    Node::Leaf(info) => {
      w.tag(0);
      put_info(w, info);
    }
    Node::Split {
      info,
      own,
      left,
      right,
    } => {
      w.tag(1);
      put_info(w, info);
      put_scope(w, own);
      put_node(w, left);
      put_node(w, right);
    }
  }
}

fn put_event(w: &mut Writer, event: &Event) {
  match event {
    Event::Split {
      at,
      own,
      left,
      right,
      hold,
    } => {
      w.tag(0);
      put_path(w, at);
      put_scope(w, own);
      put_scope(w, left);
      put_scope(w, right);
      w.nat((*hold).min(NAT_MAX));
    }
    Event::Spend { at, amount } => {
      w.tag(1);
      put_path(w, at);
      w.nat((*amount).min(NAT_MAX));
    }
    Event::Finish { at, patch } => {
      w.tag(2);
      put_path(w, at);
      put_patch(w, patch);
    }
    Event::Fail { at, patch } => {
      w.tag(3);
      put_path(w, at);
      put_patch(w, patch);
    }
    Event::Cancel { at } => {
      w.tag(4);
      put_path(w, at);
    }
    Event::Redo { at, side, extra } => {
      w.tag(5);
      put_path(w, at);
      put_dir(w, *side);
      w.nat((*extra).min(NAT_MAX));
    }
    Event::Tick { now } => {
      w.tag(6).nat((*now).min(NAT_MAX));
    }
  }
}

fn put_help(w: &mut Writer, help: &Help) {
  put_path(w, &help.at);
  put_status(w, help.status);
  put_lim(w, help.limit);
  w.nat(help.spent.min(NAT_MAX));
  put_lim(w, help.deadline);
}

fn put_crown(w: &mut Writer, crown: &Crown) {
  put_node(w, &crown.tree);
  w.count(crown.helps.len());
  crown.helps.iter().for_each(|help| put_help(w, help));
}

fn put_crown_event(w: &mut Writer, event: &CrownEvent) {
  match event {
    CrownEvent::Tree(event) => {
      w.tag(0);
      put_event(w, event);
    }
    CrownEvent::Help { at, amount } => {
      w.tag(1);
      put_path(w, at);
      w.nat((*amount).min(NAT_MAX));
    }
    CrownEvent::HelpSpend { index, amount } => {
      w.tag(2).count(*index).nat((*amount).min(NAT_MAX));
    }
    CrownEvent::HelpEnd { index, outcome } => {
      w.tag(3).count(*index).bool(match outcome {
        HelpOutcome::Finished => true,
        HelpOutcome::Failed => false,
      });
    }
  }
}

// Decoders

fn get_lim(r: &mut Reader<'_>) -> Result<Lim, WireError> {
  Ok(if let 0 = r.tag_of(2, "a limit")? {
    Lim::Unlimited
  } else {
    Lim::Value(r.nat()?)
  })
}

fn get_status(r: &mut Reader<'_>) -> Result<Status, WireError> {
  r.choice(
    "a node status",
    &[
      Status::Running,
      Status::Finished,
      Status::Failed,
      Status::Cancelled,
    ],
  )
}

fn get_dir(r: &mut Reader<'_>) -> Result<Dir, WireError> {
  r.choice("a direction", &[Dir::Left, Dir::Right])
}

fn get_path(r: &mut Reader<'_>) -> Result<Vec<Dir>, WireError> {
  r.list(get_dir)
}

fn get_help(r: &mut Reader<'_>) -> Result<Help, WireError> {
  Ok(Help {
    at: get_path(r)?,
    status: get_status(r)?,
    limit: get_lim(r)?,
    spent: r.nat()?,
    deadline: get_lim(r)?,
  })
}

fn get_crown(r: &mut Reader<'_>) -> Result<Crown, WireError> {
  let tree = get_node(r)?;
  let helps = r.list(get_help)?;
  Ok(Crown { tree, helps })
}

fn get_scope(r: &mut Reader<'_>) -> Result<Scope, WireError> {
  r.list(Reader::bool)
}

fn get_patch(r: &mut Reader<'_>) -> Result<Patch, WireError> {
  r.list(|r| r.optional(Reader::nat))
}

fn get_info(r: &mut Reader<'_>) -> Result<Info, WireError> {
  Ok(Info {
    status: get_status(r)?,
    scope: get_scope(r)?,
    limit: get_lim(r)?,
    spent: r.nat()?,
    deadline: get_lim(r)?,
    patch: get_patch(r)?,
  })
}

fn get_node(r: &mut Reader<'_>) -> Result<Node, WireError> {
  Ok(if let 0 = r.tag_of(2, "an agent tree node")? {
    Node::Leaf(get_info(r)?)
  } else {
    Node::Split {
      info: get_info(r)?,
      own: get_scope(r)?,
      left: Box::new(get_node(r)?),
      right: Box::new(get_node(r)?),
    }
  })
}

fn get_refusal(r: &mut Reader<'_>) -> Result<Refusal, WireError> {
  r.choice(
    "an agent tree refusal",
    &[
      Refusal::NoNode,
      Refusal::NotRunning,
      Refusal::NotLeaf,
      Refusal::TooDeep,
      Refusal::TooMany,
      Refusal::BadScopes,
      Refusal::NoBudget,
      Refusal::Unsettled,
      Refusal::NotRedoable,
    ],
  )
}

#[cfg(test)]
#[path = "agent_tree_tests.rs"]
mod tests;
