use crate::wire::Writer;
use crate::{Entry, Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Loaded {
  pub stored: u64,
  pub version: u64,
  pub staged: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Content {
  Kept,
  Base,
  Delta,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
  None,
  Created,
  Loaded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
  pub retire: bool,
  pub change: Change,
  pub writes: bool,
}

/// # Errors
pub fn content(loaded: Loaded) -> Result<Content, Error> {
  let mut request = Writer::new();
  request
    .tag(0)
    .nat(loaded.stored)
    .nat(loaded.version)
    .bool(loaded.staged);
  Entry::DocPlan.query(&mut request, |reply| {
    reply.choice("a content", &[Content::Kept, Content::Base, Content::Delta])
  })
}

/// # Errors
pub fn publishes(plan: Plan) -> Result<bool, Error> {
  let change = plan.change as u32;
  let mut request = Writer::new();
  request
    .tag(1)
    .bool(plan.retire)
    .tag(change)
    .bool(plan.writes);
  Entry::DocPlan.query(&mut request, crate::wire::read_bool)
}

#[cfg(test)]
#[path = "doc_plan_tests.rs"]
mod tests;
