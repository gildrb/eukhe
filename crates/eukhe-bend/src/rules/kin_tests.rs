use super::*;

/// The decisions come from the compiled core, in the tree root -> a,
/// root -> b, a -> c and a second tree y -> x: a child reaches its
/// parent, a parent its child; a sibling, a grandparent, the agent
/// itself and an agent of the other tree are refused.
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

/// Every state lands the message in the inbox, from the compiled core:
/// busy queues, idle delivers, parked wakes then delivers.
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
