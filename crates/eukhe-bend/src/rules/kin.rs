use crate::wire::Writer;
use crate::Entry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edge<'a> {
  pub child: &'a str,
  pub parent: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Message<'a> {
  pub sender: &'a str,
  pub target: &'a str,
  pub edges: &'a [Edge<'a>],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
  Parent,
  Child,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Admission {
  Admit(Relation),
  Refuse(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetState {
  Busy,
  Idle,
  Parked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Landing {
  Queue,
  Deliver,
  WakeThenDeliver,
}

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
