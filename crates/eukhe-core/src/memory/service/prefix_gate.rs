use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};

use crate::memory::compactor::NodeRequest;
use crate::memory::view::{pieces, Part};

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
mod tests {
  use super::*;

  fn request(task: &str) -> NodeRequest {
    NodeRequest {
      context: "<chat>\n0+1|a\n1+1|b\n2+1|c\n3+1|d\n</chat>".to_string(),
      task: task.to_string(),
      input: String::new(),
    }
  }

  fn part(i: u64) -> Part {
    Part { l: 0, i }
  }

  #[test]
  fn one_call_writes_a_new_prefix_and_the_others_wait_for_it() {
    let mut gate = PrefixGate::default();
    let key = prefix_key(&request("t0"));
    let admitted = [
      gate.admit(key, part(0), request("t0")),
      gate.admit(key, part(1), request("t1")),
      gate.admit(key, part(2), request("t2")),
    ];
    let after_failure = gate.finished(part(0), false);
    let after_write = gate.finished(part(1), true);
    let warm = gate.admit(key, part(3), request("t3"));
    assert_eq!(
      (admitted, after_failure, after_write, warm),
      (
        [Some(request("t0")), None, None],
        vec![(part(1), request("t1"))],
        vec![(part(2), request("t2"))],
        Some(request("t3"))
      )
    );
  }

  #[test]
  fn the_key_follows_the_marked_piece() {
    let base = request("a");
    let other_tail = NodeRequest {
      context: "<chat>\n0+1|a\n1+1|b\n2+1|c\n3+1|d\n4+1|e\n</chat>".to_string(),
      task: "b".to_string(),
      input: String::new(),
    };
    let other_block = NodeRequest {
      context: "<chat>\n0+2|ab\n2+1|c\n3+1|d\n4+1|e\n</chat>".to_string(),
      task: "a".to_string(),
      input: String::new(),
    };
    let key = prefix_key(&base);
    assert_eq!(
      [
        prefix_key(&other_tail) == key,
        prefix_key(&other_block) == key,
      ],
      [true, false]
    );
  }
}
