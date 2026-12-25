use std::collections::HashMap;
use std::sync::OnceLock;

use indexmap::{IndexMap, IndexSet};

use crate::session::Tx;
use crate::types::{AnyTaskRecord, ConversationId, ConversationOwner, TaskId, TaskState};

use super::life::OwnedWork;
use super::state::State;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TaskNode {
  pub(super) conversation_id: ConversationId,
  pub(super) owner: Option<TaskId>,
  pub(super) background: bool,
}

impl TaskNode {
  pub(super) fn of(record: &AnyTaskRecord) -> Self {
    Self {
      conversation_id: record.conversation_id,
      owner: record.owner,
      background: record.background,
    }
  }

  pub(super) fn parent(&self) -> Node {
    if let Some(owner) = self.owner {
      Node::Task(owner)
    } else {
      Node::Conversation(self.conversation_id)
    }
  }
}

pub(super) fn parent_of(record: &AnyTaskRecord) -> Node {
  TaskNode::of(record).parent()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Node {
  Task(TaskId),
  Conversation(ConversationId),
}

enum Step<'a> {
  Task(Reached<'a>),
  Conversation(ConversationId),
  Unknown,
}

pub(super) type Links = HashMap<Node, IndexSet<Node>>;

pub(super) struct Overlay {
  pub(super) tasks: IndexMap<TaskId, AnyTaskRecord>,
  pub(super) edges: HashMap<ConversationId, Option<TaskId>>,
  links: OnceLock<Links>,
}

impl Overlay {
  pub(super) fn of(tx: &Tx) -> Self {
    let tasks = tx
      .staged_tasks()
      .into_iter()
      .map(|record| (record.id, record))
      .collect();
    let edges = tx
      .staged_conversations()
      .into_iter()
      .map(|record| (record.id, owner_task(record.owner.as_ref())))
      .collect();
    Self {
      tasks,
      edges,
      links: OnceLock::new(),
    }
  }
}

pub(super) fn owner_task(owner: Option<&ConversationOwner>) -> Option<TaskId> {
  owner.map(|owner| owner.task_id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Edge {
  Unloaded,
  Loaded(Option<TaskId>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scope {
  Conversation(ConversationId),
  Roots,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Background {
  #[default]
  Boundary,
  Cross,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Walk<'a> {
  pub(super) overlay: Option<&'a Overlay>,
  pub(super) background: Background,
  pub(super) enter: Option<&'a dyn Fn(TaskId) -> bool>,
}

pub(super) struct Reached<'a> {
  pub(super) node: TaskNode,
  pub(super) live: Option<&'a AnyTaskRecord>,
}

struct Above<'a> {
  state: &'a State,
  overlay: Option<&'a Overlay>,
  at: Option<Node>,
  unknown_next: bool,
}

impl<'a> Iterator for Above<'a> {
  type Item = Step<'a>;

  fn next(&mut self) -> Option<Self::Item> {
    if self.unknown_next {
      self.unknown_next = false;
      self.at = None;
      return Some(Step::Unknown);
    }
    match self.at? {
      Node::Task(id) => {
        let Some(task) = self.state.reached(id, self.overlay) else {
          self.at = None;
          return Some(Step::Unknown);
        };
        self.at = Some(task.node.parent());
        Some(Step::Task(task))
      }
      Node::Conversation(conversation) => {
        match self.state.edge(conversation, self.overlay) {
          Edge::Unloaded => self.unknown_next = true,
          Edge::Loaded(owner) => self.at = owner.map(Node::Task),
        }
        Some(Step::Conversation(conversation))
      }
    }
  }
}

pub(super) struct WalkDown<'a> {
  state: &'a State,
  walk: Walk<'a>,
  links: Option<&'a Links>,
  pending: Vec<Node>,
  listed: Option<indexmap::set::Iter<'a, Node>>,
  linked: Option<indexmap::set::Iter<'a, Node>>,
}

impl<'a> Iterator for WalkDown<'a> {
  type Item = Reached<'a>;

  fn next(&mut self) -> Option<Reached<'a>> {
    loop {
      let child = self
        .listed
        .as_mut()
        .and_then(Iterator::next)
        .or_else(|| self.linked.as_mut().and_then(Iterator::next));
      let Some(child) = child else {
        let at = self.pending.pop()?;
        self.listed = self.state.below.get(&at).map(IndexSet::iter);
        self.linked = self
          .links
          .and_then(|links| links.get(&at))
          .map(IndexSet::iter);
        continue;
      };
      let id = match *child {
        Node::Conversation(_) => {
          self.pending.push(*child);
          continue;
        }
        Node::Task(id) => id,
      };
      let Some(task) = self.state.reached(id, self.walk.overlay) else {
        continue;
      };
      let enters = (self.walk.background == Background::Cross || !task.node.background)
        && self.walk.enter.is_none_or(|enter| enter(id));
      if enters {
        self.pending.push(*child);
      }
      return Some(task);
    }
  }
}

impl State {
  pub(super) fn edge(&self, id: ConversationId, overlay: Option<&Overlay>) -> Edge {
    if let Some(owner) = overlay.and_then(|overlay| overlay.edges.get(&id)) {
      return Edge::Loaded(*owner);
    }
    self
      .edges
      .get(&id)
      .map_or(Edge::Unloaded, |owner| Edge::Loaded(*owner))
  }

  pub(super) fn candidate<'a>(
    &'a self,
    id: TaskId,
    overlay: Option<&'a Overlay>,
  ) -> Option<&'a AnyTaskRecord> {
    overlay
      .and_then(|overlay| overlay.tasks.get(&id))
      .or_else(|| self.live.get(&id))
  }

  fn reached<'a>(&'a self, id: TaskId, overlay: Option<&'a Overlay>) -> Option<Reached<'a>> {
    let record = self.candidate(id, overlay);
    let node = record
      .map(TaskNode::of)
      .or_else(|| self.settled.get(&id).copied())?;
    Some(Reached {
      node,
      live: record.filter(|record| is_live(record)),
    })
  }

  pub(super) fn known_node(&self, id: TaskId) -> Option<TaskNode> {
    self.reached(id, None).map(|task| task.node)
  }

  fn above<'a>(&'a self, start: Node, overlay: Option<&'a Overlay>) -> Above<'a> {
    Above {
      state: self,
      overlay,
      at: Some(start),
      unknown_next: false,
    }
  }

  pub(super) fn known(&self, node: Node) -> bool {
    match node {
      Node::Task(id) => {
        (self.live.contains_key(&id) || self.settled.contains_key(&id))
          && !self.unloaded.contains(&id)
      }
      Node::Conversation(id) => match self.edges.get(&id) {
        None => false,
        Some(None) => true,
        Some(Some(owner)) => self.known(Node::Task(*owner)),
      },
    }
  }

  pub(super) fn walk_down<'a>(&'a self, start: Node, walk: Walk<'a>) -> WalkDown<'a> {
    let links = walk.overlay.map(|overlay| {
      overlay.links.get_or_init(|| {
        let mut links = Links::new();
        for record in overlay.tasks.values() {
          if self.live.contains_key(&record.id) || self.settled.contains_key(&record.id) {
            continue;
          }
          let mut child = Node::Task(record.id);
          let mut parent = Some(parent_of(record));
          while let Some(at) = parent {
            if !links.entry(at).or_default().insert(child) {
              break;
            }
            let above = match at {
              Node::Task(id) => {
                if self.live.contains_key(&id) || overlay.tasks.contains_key(&id) {
                  break;
                }
                self.settled.get(&id).map(TaskNode::parent)
              }
              Node::Conversation(id) => match self.edge(id, Some(overlay)) {
                Edge::Loaded(owner) => owner.map(Node::Task),
                Edge::Unloaded => None,
              },
            };
            if above.is_some_and(|above| {
              self
                .below
                .get(&above)
                .is_some_and(|children| children.contains(&at))
            }) {
              break;
            }
            child = at;
            parent = above;
          }
        }
        links
      })
    });
    WalkDown {
      state: self,
      walk,
      links,
      pending: vec![start],
      listed: None,
      linked: None,
    }
  }

  pub(super) fn live_below<'a>(
    &'a self,
    start: Node,
    walk: Walk<'a>,
  ) -> impl Iterator<Item = &'a AnyTaskRecord> {
    self
      .walk_down(start, walk)
      .filter(move |task| walk.background == Background::Cross || !task.node.background)
      .filter_map(|task| task.live)
  }

  pub(super) fn owned_work(&self, owner: TaskId, walk: Walk<'_>) -> OwnedWork {
    if self.live_below(Node::Task(owner), walk).next().is_some() {
      OwnedWork::Live
    } else {
      OwnedWork::Gone
    }
  }

  pub(super) fn nearest_live_above<'a>(
    &'a self,
    node: TaskNode,
    overlay: Option<&'a Overlay>,
  ) -> Option<&'a AnyTaskRecord> {
    if node.background {
      return None;
    }
    for step in self.above(node.parent(), overlay) {
      if let Step::Task(task) = step {
        if task.live.is_some() || task.node.background {
          return task.live;
        }
      }
    }
    None
  }

  pub(super) fn in_scope(&self, start: Node, scope: Scope, background: Background) -> Option<bool> {
    for step in self.above(start, None) {
      match step {
        Step::Unknown => return None,
        Step::Conversation(conversation) => {
          if scope == Scope::Conversation(conversation) {
            return Some(true);
          }
        }
        Step::Task(task) => {
          if task.node.background && background == Background::Boundary {
            return Some(false);
          }
        }
      }
    }
    Some(scope == Scope::Roots)
  }

  pub(super) fn below_cancelled(&self, start: Node) -> bool {
    if self.intent.is_empty() {
      return false;
    }
    for step in self.above(start, None) {
      match step {
        Step::Unknown => return false,
        Step::Conversation(_) => {}
        Step::Task(task) => {
          if task
            .live
            .is_some_and(|record| self.intent.contains(&record.id))
          {
            return true;
          }
          if task.node.background {
            return false;
          }
        }
      }
    }
    false
  }

  pub(super) fn idle(&self, conversation_id: Option<ConversationId>) -> bool {
    let scope = conversation_id.map_or(Scope::Roots, Scope::Conversation);
    let outside = |id: &TaskId| {
      self.live.get(id).is_none_or(|record| {
        record.background
          || self.in_scope(parent_of(record), scope, Background::Boundary) == Some(false)
      })
    };
    if !self.unloaded.iter().all(outside) {
      return false;
    }
    let busy = |start: ConversationId| {
      self
        .live_below(Node::Conversation(start), Walk::default())
        .next()
        .is_some()
    };
    if let Some(id) = conversation_id {
      !busy(id)
    } else {
      !self.roots.iter().any(|root| busy(*root))
    }
  }
}

pub(super) fn is_live(record: &AnyTaskRecord) -> bool {
  !matches!(record.state, TaskState::Terminal { .. })
}

pub(super) fn cancellation_intent(record: &AnyTaskRecord) -> bool {
  record.abort_requested || failed_outcome(record)
}

pub(super) fn failed_outcome(record: &AnyTaskRecord) -> bool {
  record
    .state
    .outcome()
    .is_some_and(|outcome| outcome.status() != crate::types::TaskOutcomeStatus::Completed)
}
