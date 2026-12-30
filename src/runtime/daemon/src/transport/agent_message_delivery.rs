use std::path::Path;

use eukhe_core::orchestration::agent_messaging::{
  agent_session_message_report, assert_agent_message_queue_capacity,
  create_agent_session_message_id, create_agent_session_message_row,
  normalize_agent_session_message, AgentMessagePromptPayload, AgentSessionMessageRowPayload,
  AGENT_MESSAGE_SOURCE, DEFAULT_AGENT_MESSAGE_MAX_PENDING_PER_SESSION,
};
use eukhe_durable::harness::types::WhenBusy;
use eukhe_durable::harness::{Conversation, Harness};
use eukhe_types::daemon::AgentMessageAudience;
use eukhe_types::input_origin::{InputOrigin, Kin};
use serde_json::{json, Value};

use crate::worker::InputRequest;

#[derive(Debug, thiserror::Error)]
pub(crate) enum DeliveryRefusal {
  #[error("{source}")]
  Message {
    #[source]
    source: anyhow::Error,
  },
  #[error("{source}")]
  QueueFull {
    #[source]
    source: anyhow::Error,
  },
}

pub(crate) struct Recipient<'a> {
  pub(crate) session_id: Option<&'a str>,
  pub(crate) active_session_id: &'a str,
  pub(crate) session_file: Option<&'a Path>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecipientRun {
  Busy,
  Idle,
}

pub(crate) struct AgentMessageDelivery {
  pub(crate) request: InputRequest,
  id: String,
  message: String,
  sender: Value,
  target: Value,
  delivery_mode: &'static str,
  child_sender_ids: Option<Vec<String>>,
}

impl AgentMessageDelivery {
  /// # Errors
  pub(crate) fn validated_message(payload: &Value) -> Result<&str, DeliveryRefusal> {
    let message = payload
      .get("message")
      .and_then(Value::as_str)
      .unwrap_or_default();
    normalize_agent_session_message(message)
      .map_err(|source| DeliveryRefusal::Message { source })?;
    Ok(message)
  }

  /// # Errors
  pub(crate) fn prepare(
    payload: &Value,
    message: &str,
    recipient: &Recipient<'_>,
    pending: usize,
    target: Value,
  ) -> Result<Self, DeliveryRefusal> {
    let sender = payload.get("sender").cloned().unwrap_or(Value::Null);
    let sender_name = ["sessionName", "sessionId", "activeSessionId", "clientId"]
      .iter()
      .find_map(|key| sender.get(*key).and_then(Value::as_str))
      .unwrap_or("unknown")
      .to_string();
    let audience = payload
      .get("audience")
      .and_then(Value::as_str)
      .and_then(AgentMessageAudience::parse)
      .unwrap_or(AgentMessageAudience::Family);
    let from = if audience == AgentMessageAudience::Peer {
      Kin::Peer
    } else if sender_parent_edge_is(&sender, recipient) {
      Kin::Child
    } else if sender
      .get("activeSessionId")
      .and_then(Value::as_str)
      .is_some()
    {
      Kin::Parent
    } else {
      Kin::User
    };
    assert_agent_message_queue_capacity(pending, DEFAULT_AGENT_MESSAGE_MAX_PENDING_PER_SESSION)
      .map_err(|source| DeliveryRefusal::QueueFull { source })?;
    let child_sender_ids = (from == Kin::Child).then(|| {
      ["activeSessionId", "sessionId"]
        .iter()
        .filter_map(|key| sender.get(*key).and_then(Value::as_str))
        .map(str::to_string)
        .collect()
    });
    let report = agent_session_message_report(&AgentMessagePromptPayload {
      message: message.to_string(),
      sender_name,
      from,
    });
    let prompt = report.render(message);
    let id = create_agent_session_message_id();
    let row = create_agent_session_message_row(&AgentSessionMessageRowPayload {
      id: &id,
      prompt: &prompt,
      message,
      from: &sender,
      from_kin: from,
      target: Some(&target),
      timestamp: crate::util::now_ms(),
    });
    let (when_busy, delivery_mode) =
      if payload.get("deliveryMode").and_then(Value::as_str) == Some("follow_up") {
        (WhenBusy::FollowUp, "follow_up")
      } else {
        (WhenBusy::Steer, "steer")
      };
    let request = InputRequest {
      text: prompt,
      images: Vec::new(),
      custom_row: Some(row),
      when_busy,
      request_id: Some(format!("agent-message:{id}")),
      origin: InputOrigin::Report { report },
    };
    Ok(Self {
      request,
      id,
      message: message.to_string(),
      sender,
      target,
      delivery_mode,
      child_sender_ids,
    })
  }

  pub(crate) async fn record_child_reply(
    &self,
    harness: &Harness,
    main: impl FnOnce() -> anyhow::Result<Conversation>,
  ) {
    let Some(sender_ids) = &self.child_sender_ids else {
      return;
    };
    let marked = async {
      eukhe_core::orchestration::children::mark_child_replied(
        harness,
        main()?.id(),
        sender_ids.clone(),
      )
      .await
    }
    .await;
    if let Err(error) = marked {
      eprintln!("eukhe: recording the child's reply failed: {error:#}");
    }
  }

  pub(crate) fn receipt(&self, run: RecipientRun) -> Value {
    use eukhe_bend::rules::kin::{land, Landing, TargetState};
    let timestamp = crate::util::now_iso();
    let mut receipt = json!({
        "id": self.id,
        "source": AGENT_MESSAGE_SOURCE,
        "target": self.target,
        "message": self.message,
        "deliveryMode": self.delivery_mode,
    });
    let state = match run {
      RecipientRun::Busy => TargetState::Busy,
      RecipientRun::Idle => TargetState::Idle,
    };
    match land(state) {
      Landing::Queue => {
        receipt["deliveryStatus"] = json!("queued");
        receipt["queuedAt"] = json!(timestamp);
      }
      Landing::Deliver | Landing::WakeThenDeliver => {
        receipt["deliveryStatus"] = json!("delivered");
        receipt["deliveredAt"] = json!(timestamp);
      }
    }
    if !self.sender.is_null() {
      receipt["from"] = self.sender.clone();
    }
    receipt
  }
}

fn sender_parent_edge_is(sender: &Value, recipient: &Recipient<'_>) -> bool {
  let text = |key: &str| sender.get(key).and_then(Value::as_str);
  if let (Some(parent), Some(own)) = (text("parentSessionId"), recipient.session_id) {
    if parent == own {
      return true;
    }
  }
  if text("parentActiveSessionId") == Some(recipient.active_session_id) {
    return true;
  }
  match (text("parentSessionPath"), recipient.session_file) {
    (Some(parent), Some(own)) => Path::new(parent) == own,
    (Some(_), None) | (None, Some(_) | None) => false,
  }
}
