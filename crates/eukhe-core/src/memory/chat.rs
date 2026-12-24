#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::Arc;

use eukhe_bend::rules::optchat::{self, Demand, LastBatch, Node, Planner, Sizes};

use super::store::{Loaded, MergeRecord, MessageMeta, NodeRecord};
use super::view::{render_parts, tiled_end, NodeTexts, Part, View};
use super::{labeled, Kind};
use super::{COMPACTION_CEILING, COMPACTION_FLOOR, JOBS, PLACEHOLDER, VIEW_CEILING, VIEW_FLOOR};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Budgets {
  pub ceiling: usize,
  pub floor: usize,
  pub compaction_ceiling: usize,
  pub compaction_floor: usize,
  pub jobs: usize,
}

impl Default for Budgets {
  fn default() -> Budgets {
    Budgets {
      ceiling: VIEW_CEILING,
      floor: VIEW_FLOOR,
      compaction_ceiling: COMPACTION_CEILING,
      compaction_floor: COMPACTION_FLOOR,
      jobs: JOBS,
    }
  }
}

#[derive(Debug, Default)]
pub(crate) struct Nodes(HashMap<Part, Arc<str>>);

impl NodeTexts for Nodes {
  fn node_text(&self, part: Part) -> Option<&str> {
    self.0.get(&part).map(AsRef::as_ref)
  }
}

impl Nodes {
  pub(crate) fn len(&self) -> usize {
    self.0.len()
  }

  pub(crate) fn iter(&self) -> impl Iterator<Item = (Part, &str)> {
    self.0.iter().map(|(part, text)| (*part, text.as_ref()))
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
  Compress { message: u64 },
  Merge { left: Arc<str>, right: Arc<str> },
}

impl Step {
  pub(crate) fn input(
    &self,
    message: impl FnOnce(u64) -> anyhow::Result<(Kind, String)>,
  ) -> anyhow::Result<String> {
    match self {
      Step::Compress { message: id } => message(*id).map(|(kind, text)| labeled(kind, &text)),
      Step::Merge { left, right } => Ok(format!("{left}\n{right}")),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Batch {
  pub merged: Vec<Part>,
  pub before: usize,
  pub after: usize,
  pub open: bool,
  pub total: u64,
}

impl Batch {
  pub(crate) fn record(&self) -> MergeRecord {
    MergeRecord {
      open: self.open,
      t: Some(self.total),
      ..MergeRecord::of(&self.merged)
    }
  }
}

#[derive(Debug)]
pub(crate) struct Chat {
  messages: Vec<MessageMeta>,
  nodes: Nodes,
  view: View,
  planner: Planner,
}

impl Chat {
  pub(crate) fn from_loaded(
    budgets: Budgets,
    loaded: Loaded,
    saved: Option<Vec<Part>>,
    problems: &mut Vec<String>,
  ) -> (Chat, Vec<MergeRecord>) {
    let total = loaded.messages.len() as u64;
    let mut nodes = Nodes::default();
    for NodeRecord { l, i, text, .. } in loaded.nodes {
      let part = Part { l, i };
      if !part.fits(total) {
        problems.push(format!(
          "skipped node {l}/{i}: it lies past the {total} messages"
        ));
        continue;
      }
      if nodes.0.contains_key(&part) {
        problems.push(format!(
          "skipped a second copy of node {}+{}",
          part.start(),
          part.count()
        ));
        continue;
      }
      nodes.0.insert(part, Arc::from(text));
    }
    let mut logged = loaded
      .merges
      .iter()
      .flat_map(|record| record.merge.iter().map(|&(l, i)| Part { l, i }))
      .peekable();
    let last_batch = match loaded.merges.last().filter(|record| record.open) {
      Some(record) if record.t < Some(total) => LastBatch::Missed,
      Some(_) => LastBatch::Shrinking,
      None => LastBatch::Settled,
    };
    let mut unlogged = Vec::new();
    let mut imported = Vec::new();
    if logged.peek().is_none() {
      if let Some(parts) = saved {
        if tiled_end(&parts, total).is_some() {
          imported = merges_building(&parts);
          unlogged.push(MergeRecord::of(&imported));
        } else {
          problems.push(format!(
            "the saved view does not tile the {total} messages: ignored it"
          ));
        }
      }
    }
    let (view, skipped) = View::fold(total, logged.chain(imported), &nodes);
    for part in skipped {
      problems.push(format!(
        "skipped the merge into {}+{}: its halves are not in the view",
        part.start(),
        part.count()
      ));
    }
    let sizes = Sizes {
      placeholder: PLACEHOLDER.len(),
      ceiling: budgets.ceiling,
      floor: budgets.floor,
      compaction_ceiling: budgets.compaction_ceiling,
      compaction_floor: budgets.compaction_floor,
      jobs: budgets.jobs,
    };
    let (planner, missed) = Planner::open(
      sizes,
      total,
      nodes
        .0
        .iter()
        .map(|(part, text)| (Node::from(*part), text.len())),
      view.parts().iter().map(|part| Node::from(*part)),
      last_batch,
    );
    let mut chat = Chat {
      messages: loaded.messages,
      nodes,
      view,
      planner,
    };
    if let Some(batch) = chat.took(missed, total) {
      unlogged.push(batch.record());
    }
    (chat, unlogged)
  }

  pub(crate) fn total(&self) -> u64 {
    self.messages.len() as u64
  }

  pub(crate) fn message(&self, id: u64) -> Option<&MessageMeta> {
    usize::try_from(id)
      .ok()
      .and_then(|at| self.messages.get(at))
  }

  pub(crate) fn messages(&self) -> &[MessageMeta] {
    &self.messages
  }

  pub(crate) fn dates(&self, part: Part) -> (&str, &str) {
    let date = |id| self.message(id).map_or("", |meta| meta.date.as_str());
    let last = part.end().min(self.total()).saturating_sub(1);
    (date(part.start()), date(last))
  }

  pub(crate) fn nodes(&self) -> &Nodes {
    &self.nodes
  }

  pub(crate) fn view(&self) -> &View {
    &self.view
  }

  pub(crate) fn busy_count(&mut self) -> usize {
    self.planner.busy_count()
  }

  pub(crate) fn first(&self) -> u64 {
    self.view.first_unbuilt(self.total(), &self.nodes)
  }

  pub(crate) fn settled(&self, end: u64) -> bool {
    self.view.settled(end, &self.nodes)
  }

  pub(crate) fn push_message(&mut self, meta: MessageMeta) -> (u64, Option<Batch>) {
    let id = self.total();
    self.messages.push(meta);
    self.view.append(id, &self.nodes);
    let batch = self.planner.message();
    (id, self.took(batch, id + 1))
  }

  fn took(&mut self, batch: Option<optchat::Batch>, total: u64) -> Option<Batch> {
    let optchat::Batch {
      merged,
      view,
      shrinking,
    } = batch?;
    let before = self.view.size();
    self.view = View::of(view.into_iter().map(Part::from).collect(), &self.nodes);
    Some(Batch {
      merged: merged.into_iter().map(Part::from).collect(),
      before,
      after: self.view.size(),
      open: shrinking,
      total,
    })
  }

  pub(crate) fn insert_node(&mut self, part: Part, text: &str) {
    self.nodes.0.insert(part, Arc::from(text));
    self.planner.built(part.into(), text.len());
    self.view.part_built(part, &self.nodes);
  }

  pub(crate) fn candidates(&mut self, demand: Demand, due: u64) -> Vec<Part> {
    parts(self.planner.candidates(demand, due))
  }

  pub(crate) fn mark_busy(&mut self, part: Part) {
    self.planner.started(part.into());
  }

  pub(crate) fn release(&mut self, part: Part) {
    self.planner.freed(part.into());
  }

  pub(crate) fn hold_for_turn(&mut self) -> Vec<Part> {
    parts(self.planner.hold())
  }

  pub(crate) fn step(&self, part: Part) -> Option<Step> {
    if part.l == 0 {
      return (part.i < self.total()).then_some(Step::Compress { message: part.i });
    }
    let [left, right] = part.children();
    Some(Step::Merge {
      left: Arc::clone(self.nodes.0.get(&left)?),
      right: Arc::clone(self.nodes.0.get(&right)?),
    })
  }

  pub(crate) fn context(&mut self, part: Part) -> String {
    render_parts(
      &parts(self.planner.context(part.into())),
      &self.nodes,
      COMPACTION_CEILING,
    )
  }

  pub(crate) fn render(&self) -> String {
    self.view.render(&self.nodes)
  }
}

fn merges_building(parts: &[Part]) -> Vec<Part> {
  let mut merges = Vec::new();
  for part in parts {
    for l in 1..=part.l {
      let first = part.start() >> l;
      merges.extend((first..first + (1 << (part.l - l))).map(|i| Part { l, i }));
    }
  }
  merges
}

fn parts(nodes: Vec<Node>) -> Vec<Part> {
  nodes.into_iter().map(Part::from).collect()
}
