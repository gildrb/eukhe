use super::*;

use serde_json::Value;

fn queue(capacity: usize) -> (mpsc::Sender<EventLine>, mpsc::Receiver<EventLine>) {
  tokio::sync::mpsc::channel(capacity)
}

fn frame(tag: &str) -> EventLine {
  event_line(serde_json::to_vec(&serde_json::json!({ "type": tag })).unwrap())
}

fn drained(rx: &mut mpsc::Receiver<EventLine>) -> Vec<Value> {
  let mut seen = Vec::new();
  while let Ok(line) = rx.try_recv() {
    seen.push(serde_json::from_slice(&line).unwrap());
  }
  seen
}

#[tokio::test]
async fn publish_reaches_only_the_attached_connection() {
  let registry = SessionSubscribers::new();
  let (first_tx, mut first_rx) = queue(8);
  let (second_tx, mut second_rx) = queue(8);
  let first = ClientSubscriptions::new("first".into(), first_tx);
  let second = ClientSubscriptions::new("second".into(), second_tx);
  first.attach(&registry, "session-1");
  let outcome = registry.publish("session-1", &frame("hello"));
  assert_eq!(outcome.delivered, 1);
  assert_eq!(outcome.lagged.len(), 0);
  // An unattached connection's queue stays empty: the frame never
  // even reaches it (the send-time routing set is the attached set).
  assert_eq!(drained(&mut second_rx).len(), 0);
  assert_eq!(drained(&mut first_rx).len(), 1);
  second.attach(&registry, "session-1");
  let outcome = registry.publish("session-1", &frame("again"));
  assert_eq!(outcome.delivered, 2);
  assert_eq!(drained(&mut first_rx).len(), 1);
  assert_eq!(drained(&mut second_rx).len(), 1);
  // A session nobody attached never registers an entry.
  registry.publish("session-2", &frame("nobody"));
  assert_eq!(drained(&mut first_rx).len(), 0);
}

#[tokio::test]
async fn detach_stops_delivery_at_the_detach_instant() {
  let registry = SessionSubscribers::new();
  let (tx, mut rx) = queue(8);
  let client = ClientSubscriptions::new("client".into(), tx);
  client.attach(&registry, "session-1");
  client.detach(&registry, "session-1");
  let outcome = registry.publish("session-1", &frame("late"));
  assert_eq!(outcome.delivered, 0);
  assert_eq!(drained(&mut rx).len(), 0);
  assert!(!client.contains("session-1"));
}

#[tokio::test]
async fn rebind_moves_the_subscription_between_ids() {
  let registry = SessionSubscribers::new();
  let (tx, mut rx) = queue(8);
  let client = ClientSubscriptions::new("client".into(), tx);
  client.attach(&registry, "stale");
  assert!(client.rebind(&registry, "stale", "current"));
  let outcome = registry.publish("stale", &frame("old-id"));
  assert_eq!(outcome.delivered, 0);
  let outcome = registry.publish("current", &frame("new-id"));
  assert_eq!(outcome.delivered, 1);
  assert!(client.contains("current"));
  assert!(!client.contains("stale"));
  // The binding notice rides the new id's subscription.
  assert_eq!(drained(&mut rx).len(), 1);
  // A rebind of a connection that was never attached stays one.
  assert!(!client.rebind(&registry, "other", "fresh"));
}

#[tokio::test]
async fn a_full_queue_drops_once_per_stall_cycle() {
  let registry = SessionSubscribers::new();
  let (tx, mut rx) = queue(2);
  let client = ClientSubscriptions::new("slow".into(), tx);
  client.attach(&registry, "session-1");
  // Fill the queue; every further publish drops, but the stall
  // cycle reports once (the log cadence the ring's Lagged had).
  let mut lagged_lines = 0;
  for index in 0..5 {
    let outcome = registry.publish("session-1", &frame(&format!("f{index}")));
    lagged_lines += outcome.lagged.len();
  }
  assert_eq!(lagged_lines, 1);
  // The frames that fit arrive in publish order.
  let frames = drained(&mut rx);
  assert_eq!(frames.len(), 2);
  assert_eq!(frames[0]["type"], "f0");
  assert_eq!(frames[1]["type"], "f1");
  // A drained queue resets the cycle: the next stall reports again.
  let outcome = registry.publish("session-1", &frame("f5"));
  assert_eq!(outcome.delivered, 1);
  let outcome = registry.publish("session-1", &frame("f6"));
  assert_eq!(outcome.lagged.len(), 0);
  let outcome = registry.publish("session-1", &frame("f7"));
  assert_eq!(outcome.lagged.len(), 1);
}

#[tokio::test]
async fn a_closed_queue_prunes_its_subscription() {
  let registry = SessionSubscribers::new();
  let (tx, rx) = queue(2);
  let client = ClientSubscriptions::new("gone".into(), tx);
  client.attach(&registry, "session-1");
  drop(rx);
  let outcome = registry.publish("session-1", &frame("after-close"));
  assert_eq!(outcome.delivered, 0);
  // The prune freed the session entry: the list stays consistent for
  // disconnect cleanup.
  client.detach_all(&registry);
  let outcome = registry.publish("session-1", &frame("after-prune"));
  assert_eq!(outcome.delivered, 0);
}

#[tokio::test]
async fn attach_is_idempotent_and_disconnect_clears_every_session() {
  let registry = SessionSubscribers::new();
  let (tx, mut rx) = queue(8);
  let client = ClientSubscriptions::new("client".into(), tx);
  client.attach(&registry, "a");
  client.attach(&registry, "a");
  client.attach(&registry, "b");
  let outcome = registry.publish("a", &frame("one"));
  assert_eq!(
    outcome.delivered, 1,
    "a duplicate attach must not double-deliver"
  );
  assert_eq!(drained(&mut rx).len(), 1);
  client.detach_all(&registry);
  assert_eq!(registry.publish("b", &frame("late")).delivered, 0);
  assert_eq!(drained(&mut rx).len(), 0);
}

#[test]
fn identity_switch_keeps_each_attachment_until_its_own_detach() -> anyhow::Result<()> {
  let registry = SessionSubscribers::new();
  let editors = SessionSubscribers::new();
  let (tx, mut rx) = queue(8);
  let client = ClientSubscriptions::new("socket".into(), tx);
  assert!(client.attach_as(&registry, &editors, "session", "a", true));
  assert!(client.attach_as(&registry, &editors, "session", "b", false));
  client.detach_as(&registry, &editors, "session", "b");
  assert_eq!(registry.publish("session", &frame("event")).delivered, 1);
  assert_eq!(editors.publish("session", &frame("editor")).delivered, 1);
  rx.close();
  let mut attachments = client.take_attachments(&registry, &editors);
  let (session, mut owners) = attachments
    .next()
    .ok_or_else(|| anyhow::anyhow!("lost the first client's attachment"))?;
  assert_eq!(session, "session");
  assert_eq!(owners.next().as_deref(), Some("a"));
  assert!(owners.next().is_none());
  assert!(attachments.next().is_none());
  assert!(!client.attach_as(&registry, &editors, "session", "late", true));
  assert_eq!(registry.publish("session", &frame("late")).delivered, 0);
  Ok(())
}
