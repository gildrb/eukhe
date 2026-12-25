use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};

use crate::memory::compactor::NodeRequest;
use crate::memory::view::{pieces, Part};

/// How many recently written prefixes count as warm.
const WARM: usize = 64;

/// The cache prefix of a compaction: the marked piece of its view, if the
/// view has one (the compactor's system prompt is the same in every call).
pub(super) fn prefix_key(request: &NodeRequest) -> u64 {
  let pieces = pieces(&request.context);
  let marked = if pieces.len() > 1 {
    pieces[0].as_str()
  } else {
    ""
  };
  let mut hasher = DefaultHasher::new();
  marked.hash(&mut hasher);
  hasher.finish()
}

/// The compactions writing a prefix, and those waiting on them.
#[derive(Debug, Default)]
pub(super) struct PrefixGate {
  warm: VecDeque<u64>,
  /// The writer of each prefix being written, with its waiters.
  writing: HashMap<u64, Writing>,
  /// The prefix each writer writes.
  writers: HashMap<Part, u64>,
}

#[derive(Debug)]
struct Writing {
  waiting: Vec<(Part, NodeRequest)>,
}

impl PrefixGate {
  /// A compaction on prefix `key` asks to start: `Some` when it may go
  /// now (the prefix is warm, or it becomes the prefix's writer), `None`
  /// when it waits for the writer.
  pub(super) fn admit(
    &mut self,
    key: u64,
    part: Part,
    request: NodeRequest,
  ) -> Option<NodeRequest> {
    if self.warm.contains(&key) {
      return Some(request);
    }
    if let Some(writing) = self.writing.get_mut(&key) {
      writing.waiting.push((part, request));
      return None;
    }
    self.writing.insert(
      key,
      Writing {
        waiting: Vec::new(),
      },
    );
    self.writers.insert(part, key);
    Some(request)
  }

  /// Compaction `part` wrote its prefix (its response started; `wrote`)
  /// or ended without writing it. Returns the compactions that may go
  /// now: every waiter once the prefix is warm, else the first waiter,
  /// which writes it instead. A writer already reported is no writer.
  pub(super) fn finished(&mut self, part: Part, wrote: bool) -> Vec<(Part, NodeRequest)> {
    let Some(key) = self.writers.remove(&part) else {
      return Vec::new();
    };
    let Some(mut writing) = self.writing.remove(&key) else {
      return Vec::new();
    };
    if wrote {
      if self.warm.len() >= WARM {
        self.warm.pop_front();
      }
      self.warm.push_back(key);
      return writing.waiting;
    }
    if writing.waiting.is_empty() {
      return Vec::new();
    }
    let next = writing.waiting.remove(0);
    self.writers.insert(next.0, key);
    self.writing.insert(key, writing);
    vec![next]
  }

  /// The compactions of the nodes `gone` names stopped (a waiting turn
  /// holds them back): their waits end, and a prefix one of them was
  /// writing goes to its first remaining waiter. Returns the compactions
  /// that may go now.
  pub(super) fn cancel(&mut self, gone: impl Fn(Part) -> bool) -> Vec<(Part, NodeRequest)> {
    for writing in self.writing.values_mut() {
      writing.waiting.retain(|(part, _)| !gone(*part));
    }
    let writers: Vec<Part> = self
      .writers
      .keys()
      .copied()
      .filter(|part| gone(*part))
      .collect();
    writers
      .into_iter()
      .flat_map(|part| self.finished(part, false))
      .collect()
  }
}

#[cfg(test)]
#[path = "prefix_gate_tests.rs"]
mod tests;
