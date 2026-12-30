use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};

use crate::session::memory::compactor::NodeRequest;
use crate::session::memory::view::{pieces, Part};

const WARM: usize = 64;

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

#[derive(Debug, Default)]
pub(super) struct PrefixGate {
  warm: VecDeque<u64>,
  writing: HashMap<u64, Writing>,
  writers: HashMap<Part, u64>,
}

#[derive(Debug)]
struct Writing {
  waiting: Vec<(Part, NodeRequest)>,
}

impl PrefixGate {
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
