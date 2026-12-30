use super::wait_idle_holds;
use crate::transcript::queued::QueuedMessages;

/// The gap between a finished turn and the start of the parked message
/// it picked up is not idle: the strip still shows the message as
/// starting and its turn has yet to run (a barrier released there
/// ended headless plans before the queued delivery rendered).
#[test]
fn a_picked_up_message_still_starting_holds_the_idle_barrier() {
  let starting = QueuedMessages {
    starting: Some("steering prompt".to_string()),
    ..QueuedMessages::default()
  };
  assert!(wait_idle_holds(false, &starting, 0));
  assert!(!wait_idle_holds(false, &QueuedMessages::default(), 0));
  assert!(wait_idle_holds(true, &QueuedMessages::default(), 0));
  assert!(wait_idle_holds(false, &QueuedMessages::default(), 1));
}
