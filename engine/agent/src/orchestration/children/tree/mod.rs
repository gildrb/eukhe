mod plan;

#[cfg(test)]
mod tests;

use eukhe_bend::rules::agent_tree::{
  self, Crown, CrownEvent, Dir, Event, HelpOutcome, Lim, Node, Patch, Refusal, Scope, Status,
};
use eukhe_chord::context::Context;
use eukhe_chord::json::{from_json, to_json};
use eukhe_durable::documents::ConversationDoc;
use eukhe_durable::session::{SessionResult, Tx};
use eukhe_durable::types::{ConversationId, DocumentReader, LatestFork};
use eukhe_types::budget::BudgetDimension;
use eukhe_types::daemon::agent_tree::{TreePlace, TreeRole};
use serde::{Deserialize, Serialize};

use crate::lifecycle::deps::{SessionRole, SessionShape};
use crate::orchestration::autonomous::read_doc;
use crate::storage::{v1_doc, Checkpoint};
pub(crate) use plan::{child_limits, dimension, hold, mask, paths, spent, unit_path};

pub(crate) const OUTSIDE_TREE: &str =
  "this session is outside the agent tree: only a tree node splits or asks a help leaf";

#[must_use]
pub fn root_place() -> TreePlace {
  TreePlace {
    role: TreeRole::Root,
    scope: vec![String::new()],
    path: String::new(),
    deadline: None,
  }
}

#[must_use]
pub(crate) fn place_of(role: &SessionRole, shape: SessionShape) -> Option<TreePlace> {
  match (&role.tree, shape) {
    (Some(place), _) => Some(place.clone()),
    (None, SessionShape::Single) if role.is_root() => Some(root_place()),
    (None, SessionShape::Single | SessionShape::Main) => None,
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub(crate) enum Slot {
  Side { dir: Dir },
  Help { index: usize },
  Root,
  External,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum End {
  Finished(Patch),
  Failed(Patch),
  Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Half {
  pub(crate) scope: Vec<String>,
  pub(crate) mask: Scope,
  pub(crate) limit: Lim,
  pub(crate) deadline: Lim,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Halves {
  pub(crate) left: Half,
  pub(crate) right: Half,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SplitRequest {
  pub(crate) left: Vec<String>,
  pub(crate) right: Vec<String>,
  pub(crate) own: Option<Vec<String>>,
  pub(crate) hold: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Facts {
  pub(crate) write_scope: Vec<String>,
  pub(crate) free: Lim,
  pub(crate) deadline: Lim,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Local {
  pub(crate) units: Vec<String>,
  crown: Crown,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) dimension: Option<BudgetDimension>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) left: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) right: Option<u64>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub(crate) helps: Vec<u64>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  redone: Vec<Dir>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TreeState {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) local: Option<Local>,
}

pub(crate) static TREE_DOC: ConversationDoc<TreeState> =
  v1_doc("eukhe.rlm.tree", LatestFork::Initial, Checkpoint::Default);

/// # Errors
pub(crate) async fn read_local(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<Option<Local>> {
  Ok(
    read_doc(reader, &TREE_DOC, conversation_id, cx)
      .await?
      .and_then(|state| state.local),
  )
}

/// # Errors
pub(crate) async fn tx_local(
  tx: &Tx,
  conversation_id: ConversationId,
) -> SessionResult<Option<Local>> {
  let value = tx.doc(&TREE_DOC, conversation_id).await?.value()?;
  Ok(from_json::<TreeState>(&value)?.local)
}

/// # Errors
pub(crate) async fn tx_put_local(
  tx: &Tx,
  conversation_id: ConversationId,
  local: &Local,
) -> SessionResult<()> {
  tx.doc(&TREE_DOC, conversation_id)
    .await?
    .set("local", to_json(local)?)?;
  Ok(())
}

fn deadline_lim(deadline: Option<u64>) -> Lim {
  deadline.map_or(Lim::Unlimited, Lim::Value)
}

fn deadline_ms(deadline: Lim) -> Option<u64> {
  if let Lim::Value(at) = deadline {
    Some(at)
  } else {
    None
  }
}

fn status_at(crown: &Crown, slot: Slot) -> Option<Status> {
  match slot {
    Slot::Side { dir } => crown.tree.at(&[dir]).map(|node| node.info().status),
    Slot::Help { index } => crown.helps.get(index).map(|help| help.status),
    Slot::Root | Slot::External => None,
  }
}

impl Local {
  #[must_use]
  pub(crate) fn open(place: &TreePlace, limit: Lim, dimension: Option<BudgetDimension>) -> Self {
    let mut units: Vec<String> = Vec::with_capacity(place.scope.len());
    for path in place.scope.iter().map(|path| unit_path(path)) {
      if !units.contains(&path) {
        units.push(path);
      }
    }
    let crown = Crown::root(vec![true; units.len()], limit, deadline_lim(place.deadline));
    Self {
      units,
      crown,
      dimension,
      left: None,
      right: None,
      helps: Vec::new(),
      redone: Vec::new(),
    }
  }

  #[must_use]
  pub(crate) fn crown(&self) -> &Crown {
    &self.crown
  }

  fn with_crown(&self, crown: Crown, units: Vec<String>) -> Self {
    Self {
      crown,
      units,
      dimension: self.dimension,
      left: self.left,
      right: self.right,
      helps: self.helps.clone(),
      redone: self.redone.clone(),
    }
  }

  /// # Errors
  pub(crate) fn step(&self, event: &CrownEvent) -> Result<Self, Refusal> {
    agent_tree::step(plan::bounds(&self.crown, event), &self.crown, event)
      .map(|crown| self.with_crown(crown, self.units.clone()))
  }

  #[must_use]
  pub(crate) fn free(&self) -> Lim {
    agent_tree::free(&self.crown, &[]).unwrap_or(Lim::Value(0))
  }

  #[must_use]
  pub(crate) fn facts(&self) -> Facts {
    let own = match &self.crown.tree {
      Node::Leaf(info) => &info.scope,
      Node::Split { own, .. } => own,
    };
    Facts {
      write_scope: paths(&self.units, own),
      free: self.free(),
      deadline: self.crown.tree.info().deadline,
    }
  }

  /// # Errors
  pub(crate) fn split(
    &self,
    request: &SplitRequest,
    worst_request: u64,
  ) -> Result<(Self, Halves), Refusal> {
    let normal = |paths: &[String]| paths.iter().map(|path| unit_path(path)).collect::<Vec<_>>();
    let (left, right) = (normal(&request.left), normal(&request.right));
    let own = request.own.as_deref().map(normal);
    let (crown, units) = left.iter().chain(&right).chain(own.iter().flatten()).fold(
      (self.crown.clone(), self.units.clone()),
      |(crown, units), path| plan::refine(crown, units, path),
    );
    let (left_mask, right_mask) = (mask(&units, &left), mask(&units, &right));
    let own_mask = if let Some(own) = &own {
      mask(&units, own)
    } else {
      plan::rest(&crown.tree.info().scope, &left_mask, &right_mask)
    };
    let hold = request
      .hold
      .unwrap_or_else(|| plan::hold(self.free(), worst_request));
    let event = CrownEvent::Tree(Event::Split {
      at: Vec::new(),
      own: own_mask,
      left: left_mask.clone(),
      right: right_mask.clone(),
      hold,
    });
    let split = agent_tree::step(plan::bounds(&crown, &event), &crown, &event)?;
    let half = |dir: Dir, mask: Scope| {
      let info = split
        .tree
        .at(&[dir])
        .map_or_else(|| split.tree.info(), Node::info);
      Half {
        scope: paths(&units, &mask),
        mask,
        limit: info.limit,
        deadline: info.deadline,
      }
    };
    let halves = Halves {
      left: half(Dir::Left, left_mask),
      right: half(Dir::Right, right_mask),
    };
    Ok((self.with_crown(split, units), halves))
  }

  /// # Errors
  pub(crate) fn help(&self, amount: u64) -> Result<(Self, usize), Refusal> {
    let next = self.step(&CrownEvent::Help {
      at: Vec::new(),
      amount,
    })?;
    let index = next.crown.helps.len().saturating_sub(1);
    Ok((next, index))
  }

  #[must_use]
  pub(crate) fn help_amount(&self) -> u64 {
    hold(self.free(), 0)
  }

  #[must_use]
  pub(crate) fn settle(&self, slot: Slot, spent: u64, end: &End) -> Self {
    let crown = self.crown();
    let after =
      |local: &Self, event: CrownEvent| local.step(&event).unwrap_or_else(|_| local.clone());
    match slot {
      Slot::Side { dir } => {
        let at = vec![dir];
        let amount = crown
          .tree
          .at(&at)
          .map_or(0, |node| spent.saturating_sub(node.info().spent));
        let charge = match agent_tree::free(crown, &at) {
          Some(Lim::Value(free)) => amount.min(free),
          Some(Lim::Unlimited) => amount,
          None => 0,
        };
        let charged = after(
          self,
          CrownEvent::Tree(Event::Spend {
            at: at.clone(),
            amount: charge,
          }),
        );
        let event = match end {
          End::Finished(patch) => Event::Finish {
            at,
            patch: patch.clone(),
          },
          End::Failed(patch) => Event::Fail {
            at,
            patch: patch.clone(),
          },
          End::Cancelled => Event::Cancel { at },
        };
        after(&charged, CrownEvent::Tree(event))
      }
      Slot::Help { index } => {
        let charge = crown.helps.get(index).map_or(0, |help| {
          let amount = spent.saturating_sub(help.spent);
          match help.limit {
            Lim::Value(limit) => amount.min(limit.saturating_sub(help.spent)),
            Lim::Unlimited => amount,
          }
        });
        let charged = after(
          self,
          CrownEvent::HelpSpend {
            index,
            amount: charge,
          },
        );
        let outcome = match end {
          End::Finished(_) => HelpOutcome::Finished,
          End::Failed(_) | End::Cancelled => HelpOutcome::Failed,
        };
        after(&charged, CrownEvent::HelpEnd { index, outcome })
      }
      Slot::Root | Slot::External => self.clone(),
    }
  }

  /// # Errors
  pub(crate) fn redo(&self, dir: Dir, extra: u64) -> Result<Self, Refusal> {
    if self.redone.contains(&dir) {
      return Err(Refusal::NotRedoable);
    }
    let mut next = self.step(&CrownEvent::Tree(Event::Redo {
      at: Vec::new(),
      side: dir,
      extra,
    }))?;
    next.redone.push(dir);
    Ok(next)
  }

  #[must_use]
  pub(crate) fn tick(&self, now: u64) -> (Self, Vec<u64>) {
    let before = self.crown();
    let Ok(next) = self.step(&CrownEvent::Tree(Event::Tick { now })) else {
      return (self.clone(), Vec::new());
    };
    let after = next.crown();
    let cancelled = |slot: Slot| {
      status_at(before, slot).is_some_and(Status::is_running)
        && status_at(after, slot) == Some(Status::Cancelled)
    };
    let sides = [(Dir::Left, self.left), (Dir::Right, self.right)]
      .into_iter()
      .filter_map(|(dir, task)| task.filter(|_| cancelled(Slot::Side { dir })));
    let helps = self
      .helps
      .iter()
      .enumerate()
      .filter(|(index, _)| cancelled(Slot::Help { index: *index }))
      .map(|(_, task)| *task);
    let tasks = sides.chain(helps).collect();
    (next, tasks)
  }

  #[must_use]
  pub(crate) fn deadline_of(deadline: Lim) -> Option<u64> {
    deadline_ms(deadline)
  }
}
