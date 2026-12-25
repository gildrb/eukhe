use super::*;
use serde_json::json;

#[test]
fn sent_agent_message_json_matches_ts_wire_shape() {
  let sent = KernelSentAgentMessage {
    id: "agentmsg_1".to_string(),
    message: "Ping.\nThen report back.".to_string(),
    delivery_status: SentDeliveryStatus::Delivered,
    receiver_role: Some(ReceiverRole::Parent),
    target: SentAgentMessageTarget {
      active_session_id: "worker-active".to_string(),
      session_id: "worker-session".to_string(),
      session_name: Some("Worker".to_string()),
    },
  };
  assert_eq!(
    sent.to_json(),
    json!({
        "id": "agentmsg_1",
        "message": "Ping.\nThen report back.",
        "deliveryStatus": "delivered",
        "receiverRole": "parent",
        "target": {
            "activeSessionId": "worker-active",
            "sessionId": "worker-session",
            "sessionName": "Worker",
        },
    })
  );
  // The queued receipt without a role or session name omits both.
  let queued = KernelSentAgentMessage {
    id: "agentmsg_2".to_string(),
    message: "Ping.".to_string(),
    delivery_status: SentDeliveryStatus::Queued,
    receiver_role: None,
    target: SentAgentMessageTarget {
      active_session_id: "a1".to_string(),
      session_id: "s1".to_string(),
      session_name: None,
    },
  };
  assert_eq!(
    queued.to_json(),
    json!({
        "id": "agentmsg_2",
        "message": "Ping.",
        "deliveryStatus": "queued",
        "target": { "activeSessionId": "a1", "sessionId": "s1" },
    })
  );
}
