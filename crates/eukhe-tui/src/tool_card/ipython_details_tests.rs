use super::*;

#[test]
fn parse_sent_agent_message_shapes() {
  // The delivered receipt with a full target and role.
  let delivered = parse_sent_agent_message(&serde_json::json!({
      "id": "agentmsg_1",
      "message": "Ping.",
      "deliveryStatus": "delivered",
      "receiverRole": "parent",
      "target": { "activeSessionId": "a1", "sessionId": "s1", "sessionName": "Worker" },
  }))
  .expect("delivered receipt");
  assert!(delivered.delivered);
  assert_eq!(delivered.message, "Ping.");
  assert_eq!(delivered.counterpart, "Worker");
  // Name -> active session id -> session id -> unknown (TS
  // `formatAgentMessageParticipant` fallback order).
  let by_active = parse_sent_agent_message(&serde_json::json!({
      "id": "agentmsg_2",
      "message": "Ping.",
      "deliveryStatus": "queued",
      "receiverRole": "child",
      "target": { "activeSessionId": "a1", "sessionId": "s1" },
  }))
  .expect("queued receipt");
  assert!(!by_active.delivered);
  assert_eq!(by_active.counterpart, "a1");
  let by_session = parse_sent_agent_message(&serde_json::json!({
      "id": "agentmsg_3",
      "message": "Ping.",
      "deliveryStatus": "queued",
      "target": { "sessionId": "s1" },
  }))
  .expect("bare target");
  assert_eq!(by_session.counterpart, "s1");
  let unknown = parse_sent_agent_message(&serde_json::json!({
      "id": "agentmsg_4",
      "message": "Ping.",
      "deliveryStatus": "queued",
  }))
  .expect("missing target falls back to unknown");
  assert_eq!(unknown.counterpart, "unknown");
  // A missing message renders nothing.
  assert!(parse_sent_agent_message(&serde_json::json!({
      "id": "agentmsg_5",
      "deliveryStatus": "delivered",
  }))
  .is_none());
}
