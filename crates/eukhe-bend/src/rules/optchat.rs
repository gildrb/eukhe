use crate::wire::{saturate, Reader, WireError, Writer, NAT_MAX};
use crate::{expect_core, Entry, Stepper};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Node {
  pub l: u32,
  pub i: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sizes {
  pub placeholder: usize,
  pub ceiling: usize,
  pub floor: usize,
  pub compaction_ceiling: usize,
  pub compaction_floor: usize,
  pub jobs: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LastBatch {
  Settled,
  Shrinking,
  Missed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
  pub merged: Vec<Node>,
  pub view: Vec<Node>,
  pub shrinking: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Demand {
  Background,
  Turn,
}

#[derive(Debug)]
pub struct Planner {
  stepper: Stepper,
}

impl Planner {
  pub fn open(
    sizes: Sizes,
    total: u64,
    built: impl ExactSizeIterator<Item = (Node, usize)>,
    view: impl ExactSizeIterator<Item = Node>,
    last: LastBatch,
  ) -> (Self, Option<Batch>) {
    let opened = Stepper::open_with(
      Entry::Optchat,
      |w| {
        w.nat(saturate(sizes.placeholder))
          .nat(saturate(sizes.ceiling))
          .nat(saturate(sizes.floor))
          .nat(saturate(sizes.compaction_ceiling))
          .nat(saturate(sizes.compaction_floor))
          .nat(saturate(sizes.jobs))
          .nat(total)
          .count(built.len());
        for (node, size) in built {
          put_node(w, node);
          w.nat(saturate(size));
        }
        w.count(view.len());
        for node in view {
          put_node(w, node);
        }
        w.bool(last != LastBatch::Settled)
          .bool(last == LastBatch::Missed);
      },
      get_batch,
    );
    let (stepper, batch) = expect_core(Entry::Optchat, opened);
    (Planner { stepper }, batch)
  }

  pub fn message(&mut self) -> Option<Batch> {
    self.stepper.decide(
      |w| {
        w.tag(0);
      },
      get_batch,
    )
  }

  pub fn built(&mut self, node: Node, size: usize) {
    self.stepper.decide(
      |w| {
        w.tag(1);
        put_node(w, node);
        w.nat(saturate(size));
      },
      get_done,
    );
  }

  pub fn started(&mut self, node: Node) {
    self.node_event(2, node);
  }

  pub fn freed(&mut self, node: Node) {
    self.node_event(3, node);
  }

  pub fn hold(&mut self) -> Vec<Node> {
    self.stepper.decide(
      |w| {
        w.tag(4);
      },
      get_nodes,
    )
  }

  pub fn candidates(&mut self, demand: Demand, due: u64) -> Vec<Node> {
    let tag = demand as u32 + 5;
    self.stepper.decide(
      |w| {
        w.tag(tag).nat(due.min(NAT_MAX));
      },
      get_nodes,
    )
  }

  pub fn context(&mut self, node: Node) -> Vec<Node> {
    self.stepper.decide(
      |w| {
        w.tag(7);
        put_node(w, node);
      },
      get_nodes,
    )
  }

  pub fn busy_count(&mut self) -> usize {
    self.stepper.decide(
      |w| {
        w.tag(8);
      },
      get_count,
    )
  }

  fn node_event(&mut self, tag: u32, node: Node) {
    self.stepper.decide(
      |w| {
        w.tag(tag);
        put_node(w, node);
      },
      get_done,
    );
  }
}

fn put_node(request: &mut Writer, node: Node) {
  request.nat(u64::from(node.l)).nat(node.i);
}

fn get_node(reader: &mut Reader<'_>) -> Result<Node, WireError> {
  let l = reader.u32()?;
  let i = reader.nat()?;
  Ok(Node { l, i })
}

fn get_nodes(reader: &mut Reader<'_>) -> Result<Vec<Node>, WireError> {
  reader.list(get_node)
}

fn get_batch(reader: &mut Reader<'_>) -> Result<Option<Batch>, WireError> {
  Ok(if reader.tag_of(2, "a batch: none or ran")? == 0 {
    None
  } else {
    let merged = get_nodes(reader)?;
    let view = get_nodes(reader)?;
    let shrinking = reader.bool()?;
    Some(Batch {
      merged,
      view,
      shrinking,
    })
  })
}

fn get_done(reader: &mut Reader<'_>) -> Result<(), WireError> {
  reader.tag_of(1, "an event's answer: done")?;
  Ok(())
}

fn get_count(reader: &mut Reader<'_>) -> Result<usize, WireError> {
  reader.count()
}

#[cfg(test)]
#[path = "optchat_tests.rs"]
mod tests;
