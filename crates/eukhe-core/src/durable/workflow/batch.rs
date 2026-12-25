use std::path::{Component, Path};

use eukhe_bend::rules::agent_tree::{
  overlay, step, Bounds, Crown, CrownEvent, Dir, Event, Lim, Node, Patch, Refusal, Scope, Status,
};
use serde::{Deserialize, Serialize};

const MARGIN_MS: u64 = 120_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Room {
  #[serde(default)]
  pub(crate) path: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) limit: Option<Limit>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) deadline: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Limit {
  pub(crate) key: String,
  #[serde(rename = "ledgerAmount")]
  pub(crate) amount: u64,
}

impl<'de> Deserialize<'de> for Limit {
  fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
  where
    D: serde::Deserializer<'de>,
  {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored {
      Ledger {
        key: String,
        #[serde(rename = "ledgerAmount")]
        amount: u64,
      },
      Legacy {
        key: String,
        amount: u64,
      },
    }
    match Stored::deserialize(deserializer)? {
      Stored::Ledger { key, amount } => Ok(Self { key, amount }),
      Stored::Legacy { key, amount } => {
        let scale = match key.as_str() {
          "cost_usd" => 1_000_000,
          "time_s" => 1_000,
          _ => 1,
        };
        let Some(amount) = amount.checked_mul(scale) else {
          return Err(::core::convert::Into::into({
            <D::Error as serde::de::Error>::custom(
              "legacy workflow budget exceeds ledger precision",
            )
          }));
        };
        Ok(Self { key, amount })
      }
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Leaf {
  pub(crate) ordinal: u32,
  pub(crate) path: String,
  pub(crate) scope: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Outcome {
  Finished,
  Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct End {
  pub(crate) leaf: usize,
  pub(crate) outcome: Outcome,
  pub(crate) patch: Patch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Batch {
  pub(crate) units: Vec<String>,
  pub(crate) room: Room,
  pub(crate) leaves: Vec<Leaf>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub(crate) ends: Vec<End>,
  #[serde(default)]
  pub(crate) cancelled: bool,
}

pub(crate) const NEEDS_FILES: &str = "a writing agent needs its files";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum BatchRefusal {
  #[error("{}", NEEDS_FILES)]
  NoScope,
  #[error("agent(prompt, opts): scope paths are relative paths inside the workspace, not {path}")]
  BadPath { path: String },
  #[error("{path} lies outside this session's scope ({scope})")]
  OutsideSession { path: String, scope: String },
  #[error("{path} belongs to a running writing batch of this workflow (agents {ordinals})")]
  Busy { path: String, ordinals: String },
  #[error("the writing agents started together must name disjoint files")]
  Overlap,
  #[error("the budget has no room for a writing agent")]
  NoRoom,
  #[error("{}", .0.text())]
  Core(Refusal),
}

fn bounds(batch: &Batch) -> Bounds {
  Bounds {
    max_depth: levels(batch.leaves.len()),
    max_nodes: super::tree::nodes(batch.leaves.len()),
    margin: batch.room.deadline.map_or(0, |_| MARGIN_MS),
  }
}

fn lim(value: Option<u64>) -> Lim {
  if let Some(value) = value {
    Lim::Value(value)
  } else {
    Lim::Unlimited
  }
}

fn dirs(path: &str) -> Vec<Dir> {
  path
    .chars()
    .map(|step| if step == 'L' { Dir::Left } else { Dir::Right })
    .collect()
}

fn path_text(dirs: &[Dir]) -> String {
  dirs
    .iter()
    .map(|dir| if *dir == Dir::Left { 'L' } else { 'R' })
    .collect()
}

fn shape(n: usize) -> Vec<Vec<Dir>> {
  match n {
    0 => Vec::new(),
    1 => vec![Vec::new()],
    _ => {
      let left = n.div_ceil(2);
      let under = |dir: Dir, count: usize| {
        shape(count).into_iter().map(move |mut path| {
          path.insert(0, dir);
          path
        })
      };
      under(Dir::Left, left)
        .chain(under(Dir::Right, n - left))
        .collect()
    }
  }
}

fn levels(n: usize) -> u64 {
  u64::from(n.saturating_sub(1).bit_width())
}

fn normalized(path: &str, workspace: Option<&Path>) -> Result<String, BatchRefusal> {
  let bad = || BatchRefusal::BadPath {
    path: path.to_owned(),
  };
  let target = Path::new(path.trim());
  let relative = if target.is_absolute() {
    let Some(relative) = workspace.and_then(|root| target.strip_prefix(root).ok()) else {
      return Err(bad());
    };
    relative
  } else {
    target
  };
  relative
    .components()
    .try_fold(Vec::new(), |mut parts, component| match component {
      Component::Normal(part) => {
        parts.push(part.to_string_lossy().into_owned());
        Ok(parts)
      }
      Component::CurDir => Ok(parts),
      Component::ParentDir | Component::RootDir | Component::Prefix(_) => Err(bad()),
    })
    .map(|parts| parts.join("/"))
}

fn within(inner: &str, outer: &str) -> bool {
  Path::new(inner).starts_with(outer)
}

fn mask(units: &[String], scope: &[String]) -> Scope {
  units
    .iter()
    .map(|unit| scope.iter().any(|path| within(unit, path)))
    .collect()
}

fn any(masks: &[Scope], units: usize) -> Scope {
  (0..units)
    .map(|unit| masks.iter().any(|mask| mask[unit]))
    .collect()
}

fn splits(at: &[Dir], masks: &[Scope], units: usize) -> Vec<Event> {
  if masks.len() < 2 {
    return Vec::new();
  }
  let (left, right) = masks.split_at(masks.len().div_ceil(2));
  let own = vec![false; units];
  let below = |dir: Dir, half: &[Scope]| {
    let mut path = at.to_vec();
    path.push(dir);
    splits(&path, half, units)
  };
  let mut events = vec![Event::Split {
    at: at.to_vec(),
    own,
    left: any(left, units),
    right: any(right, units),
    hold: 0,
  }];
  events.extend(below(Dir::Left, left));
  events.extend(below(Dir::Right, right));
  events
}

fn tree(bounds: Bounds, crown: &Crown, event: Event) -> Result<Crown, Refusal> {
  step(bounds, crown, &CrownEvent::Tree(event))
}

fn held(batch: &Batch) -> impl Iterator<Item = (&str, u32)> {
  batch
    .leaves
    .iter()
    .enumerate()
    .filter(|(index, _)| batch.ends.iter().all(|end| end.leaf != *index))
    .flat_map(|(_, leaf)| {
      leaf
        .scope
        .iter()
        .map(move |path| (path.as_str(), leaf.ordinal))
    })
}

fn disjoint(scopes: &[Vec<String>]) -> bool {
  scopes.iter().enumerate().all(|(at, scope)| {
    scopes[at + 1..].iter().all(|other| {
      scope.iter().all(|path| {
        other
          .iter()
          .all(|outer| !within(path, outer) && !within(outer, path))
      })
    })
  })
}

fn checked(
  session: &[String],
  running: &[&Batch],
  agents: &[(u32, Vec<String>)],
  workspace: Option<&Path>,
) -> Result<Vec<Vec<String>>, BatchRefusal> {
  let mut scopes = Vec::with_capacity(agents.len());
  for (_, scope) in agents {
    if scope.is_empty() {
      return Err(BatchRefusal::NoScope);
    }
    let paths = scope
      .iter()
      .map(|path| normalized(path, workspace))
      .collect::<Result<Vec<_>, _>>()?;
    if let Some(path) = paths
      .iter()
      .find(|path| !session.iter().any(|outer| within(path, outer)))
    {
      return Err(BatchRefusal::OutsideSession {
        path: path.clone(),
        scope: session.join(", "),
      });
    }
    scopes.push(paths);
  }
  let held_paths: Vec<(&str, u32)> = running.iter().copied().flat_map(held).collect();
  if let Some(refusal) = scopes.iter().flatten().find_map(|path| {
    let ordinals: Vec<String> = held_paths
      .iter()
      .copied()
      .filter(|(other, _)| within(path, other) || within(other, path))
      .map(|(_, ordinal)| ordinal.to_string())
      .collect();
    (!ordinals.is_empty()).then(|| BatchRefusal::Busy {
      path: path.clone(),
      ordinals: ordinals.join(", "),
    })
  }) {
    return Err(refusal);
  }
  if !disjoint(&scopes) {
    return Err(BatchRefusal::Overlap);
  }
  Ok(scopes)
}

fn laid_out(room: Room, agents: &[(u32, Vec<String>)], scopes: &[Vec<String>]) -> Batch {
  let mut units: Vec<String> = scopes.iter().flatten().cloned().collect();
  units.sort();
  units.dedup();
  Batch {
    leaves: agents
      .iter()
      .zip(scopes)
      .zip(shape(agents.len()))
      .map(|(((ordinal, _), scope), path)| Leaf {
        ordinal: *ordinal,
        path: path_text(&path),
        scope: scope.clone(),
      })
      .collect(),
    units,
    room,
    ends: Vec::new(),
    cancelled: false,
  }
}

/// # Errors
pub(crate) fn plan(
  room: Room,
  session: &[String],
  running: &[&Batch],
  agents: &[(u32, Vec<String>)],
  workspace: Option<&Path>,
) -> Result<Batch, BatchRefusal> {
  let scopes = checked(session, running, agents, workspace)?;
  let batch = laid_out(room, agents, &scopes);
  admitted(&batch)?;
  Ok(batch)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Wave {
  Batch(Batch),
  Full,
}

/// # Errors
pub(crate) fn wave(
  room: &Room,
  session: &[String],
  running: &[&Batch],
  agents: &[(u32, Vec<String>)],
  slots: usize,
  workspace: Option<&Path>,
) -> Result<Wave, BatchRefusal> {
  let scopes = checked(session, running, agents, workspace)?;
  let most = slots.min(agents.len());
  for count in (1..=most).rev() {
    let batch = laid_out(room.clone(), &agents[..count], &scopes[..count]);
    match admitted(&batch) {
      Ok(_) => return Ok(Wave::Batch(batch)),
      Err(BatchRefusal::Core(Refusal::NoBudget)) => {}
      Err(
        refusal @ (BatchRefusal::NoScope
        | BatchRefusal::BadPath { .. }
        | BatchRefusal::OutsideSession { .. }
        | BatchRefusal::Busy { .. }
        | BatchRefusal::Overlap
        | BatchRefusal::NoRoom
        | BatchRefusal::Core(
          Refusal::NoNode
          | Refusal::NotRunning
          | Refusal::NotLeaf
          | Refusal::TooDeep
          | Refusal::TooMany
          | Refusal::BadScopes
          | Refusal::Unsettled
          | Refusal::NotRedoable,
        )),
      ) => return Err(refusal),
    }
  }
  Ok(Wave::Full)
}

fn admitted(batch: &Batch) -> Result<Crown, BatchRefusal> {
  let units = batch.units.len();
  let masks: Vec<Scope> = batch
    .leaves
    .iter()
    .map(|leaf| mask(&batch.units, &leaf.scope))
    .collect();
  let root = Crown::root(
    any(&masks, units),
    lim(batch.room.limit.as_ref().map(|limit| limit.amount)),
    lim(batch.room.deadline),
  );
  let bounds = bounds(batch);
  if batch.room.limit.is_some() {
    tree(
      bounds,
      &root,
      Event::Spend {
        at: Vec::new(),
        amount: 1,
      },
    )
    .map_err(BatchRefusal::Core)?;
  }
  splits(&[], &masks, units)
    .into_iter()
    .try_fold(root, |crown, event| tree(bounds, &crown, event))
    .map_err(|refusal| match refusal {
      Refusal::BadScopes => BatchRefusal::Overlap,
      Refusal::NoNode
      | Refusal::NotRunning
      | Refusal::NotLeaf
      | Refusal::TooMany
      | Refusal::TooDeep
      | Refusal::NoBudget
      | Refusal::Unsettled
      | Refusal::NotRedoable => BatchRefusal::Core(refusal),
    })
}

fn integration(node: &Node, units: usize) -> Option<Patch> {
  let Node::Split {
    info, left, right, ..
  } = node
  else {
    return None;
  };
  let children = [left.info(), right.info()];
  if !info.status.is_running() || children.iter().any(|child| child.status.is_running()) {
    return None;
  }
  let start = if info.patch.is_empty() {
    vec![None; units]
  } else {
    info.patch.clone()
  };
  Some(
    children
      .into_iter()
      .filter(|child| child.status == Status::Finished && !child.patch.is_empty())
      .fold(start, |patch, child| {
        overlay(&patch, &child.patch, &child.scope).patch
      }),
  )
}

fn integrate(bounds: Bounds, crown: Crown, leaf: &[Dir], units: usize) -> Result<Crown, Refusal> {
  let mut crown = crown;
  for depth in (0..leaf.len()).rev() {
    let at = &leaf[..depth];
    let Some(patch) = crown.tree.at(at).and_then(|node| integration(node, units)) else {
      break;
    };
    crown = tree(
      bounds,
      &crown,
      Event::Finish {
        at: at.to_vec(),
        patch,
      },
    )?;
  }
  Ok(crown)
}

/// # Errors
pub(crate) fn crown(batch: &Batch) -> Result<Crown, BatchRefusal> {
  let bounds = bounds(batch);
  let units = batch.units.len();
  let mut crown = admitted(batch)?;
  for end in &batch.ends {
    let Some(leaf) = batch.leaves.get(end.leaf) else {
      return Err(BatchRefusal::Core(Refusal::NoNode));
    };
    let at = dirs(&leaf.path);
    let event = match end.outcome {
      Outcome::Finished => Event::Finish {
        at: at.clone(),
        patch: end.patch.clone(),
      },
      Outcome::Failed => Event::Fail {
        at: at.clone(),
        patch: end.patch.clone(),
      },
    };
    crown = tree(bounds, &crown, event)
      .and_then(|crown| integrate(bounds, crown, &at, units))
      .map_err(BatchRefusal::Core)?;
  }
  if batch.cancelled {
    crown = tree(bounds, &crown, Event::Cancel { at: Vec::new() }).map_err(BatchRefusal::Core)?;
  }
  Ok(crown)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LeafPlace {
  pub(crate) path: String,
  pub(crate) mask: Scope,
  pub(crate) limit: Lim,
  pub(crate) deadline: Lim,
}

pub(crate) fn place(batch: &Batch, crown: &Crown, ordinal: u32) -> Option<LeafPlace> {
  let leaf = batch.leaves.iter().find(|leaf| leaf.ordinal == ordinal)?;
  let info = crown.tree.at(&dirs(&leaf.path))?.info();
  Some(LeafPlace {
    path: leaf.path.clone(),
    mask: info.scope.clone(),
    limit: info.limit,
    deadline: info.deadline,
  })
}

impl Batch {
  pub(crate) fn ended(mut self, ordinal: u32, outcome: Outcome, patch: Patch) -> Self {
    let Some(leaf) = self.leaves.iter().position(|leaf| leaf.ordinal == ordinal) else {
      return self;
    };
    if self.ends.iter().all(|end| end.leaf != leaf) {
      self.ends.push(End {
        leaf,
        outcome,
        patch,
      });
    }
    self
  }

  pub(crate) fn settled(&self) -> bool {
    self.cancelled || self.ends.len() == self.leaves.len()
  }
}
