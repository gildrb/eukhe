use crate::wire::Writer;
use crate::Entry;

/// An edge of the agent tree: `parent` spawned `child`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edge<'a> {
  /// The spawned agent.
  pub child: &'a str,
  /// The agent that spawned it.
  pub parent: &'a str,
}

/// A message to admit: who sends it, to whom, in which tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Message<'a> {
  /// The sending agent.
  pub sender: &'a str,
  /// The agent the message is for.
  pub target: &'a str,
  /// Every edge of the tree the sender knows.
  pub edges: &'a [Edge<'a>],
}

/// What the target is, seen from the sender.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
  /// The target spawned the sender.
  Parent,
  /// The sender spawned the target.
  Child,
}

/// The decision on a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Admission {
  /// The message may go: the target is the sender's parent or child.
  Admit(Relation),
  /// The message may not go; the text says why (the error the sender sees).
  Refuse(String),
}

/// The target's state when an admitted message reaches it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetState {
  /// It is running a turn.
  Busy,
  /// It is live and waiting for input.
  Idle,
  /// It is parked: no worker runs it.
  Parked,
}

/// How an admitted message reaches the target's inbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Landing {
  /// Queued; the target reads it after its turn.
  Queue,
  /// Delivered now.
  Deliver,
  /// The target is woken, then the message is delivered.
  WakeThenDeliver,
}

/// The decision on `message`, from the compiled core.
#[must_use]
pub fn admit(message: &Message<'_>) -> Admission {
  let mut request = Writer::new();
  request
    .tag(0)
    .str(message.sender)
    .str(message.target)
    .count(message.edges.len());
  for edge in message.edges {
    request.str(edge.child);
  }
  request.list(message.edges, |w, edge| {
    w.str(edge.parent);
  });
  Entry::Kin.evaluate(&mut request, |reader| {
    if reader.tag_of(2, "a kin verdict")? != 0 {
      return Ok(Admission::Refuse(reader.str()?.to_owned()));
    }
    reader
      .choice("a kin relation", &[Relation::Parent, Relation::Child])
      .map(Admission::Admit)
  })
}

/// How an admitted message reaches a target in `state`, from the compiled
/// core.
#[must_use]
pub fn land(state: TargetState) -> Landing {
  let code = state as u32;
  Entry::Kin.evaluate(Writer::new().tag(1).tag(code), |reader| {
    reader.choice(
      "a kin landing",
      &[Landing::Queue, Landing::Deliver, Landing::WakeThenDeliver],
    )
  })
}

#[cfg(test)]
#[path = "kin_tests.rs"]
mod tests;
