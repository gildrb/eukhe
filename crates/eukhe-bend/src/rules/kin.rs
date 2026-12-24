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
mod tests {
  use super::*;

  #[test]
  fn the_core_decides_who_may_message_whom() {
    let edge = |child, parent| Edge { child, parent };
    let edges = [
      edge("a", "root"),
      edge("b", "root"),
      edge("c", "a"),
      edge("x", "y"),
    ];
    let message = |sender, target| {
      admit(&Message {
        sender,
        target,
        edges: &edges,
      })
    };
    let refused = |text: &str| Admission::Refuse(text.to_owned());
    let not_kin = "agents message only their parent and their own children";
    assert_eq!(
      [
        message("a", "root"),
        message("root", "a"),
        message("a", "b"),
        message("c", "root"),
        message("a", "a"),
        message("x", "a"),
      ],
      [
        Admission::Admit(Relation::Parent),
        Admission::Admit(Relation::Child),
        refused(not_kin),
        refused(not_kin),
        refused("an agent cannot message itself"),
        refused(not_kin),
      ]
    );
  }

  #[test]
  fn the_core_lands_a_message_in_every_state() {
    assert_eq!(
      [
        land(TargetState::Busy),
        land(TargetState::Idle),
        land(TargetState::Parked),
      ],
      [Landing::Queue, Landing::Deliver, Landing::WakeThenDeliver]
    );
  }
}
