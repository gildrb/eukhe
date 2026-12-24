use std::future::Future;

use eukhe_types::daemon::AgentMessageAudience;
use eukhe_types::input_origin::{Kin, Report};
use serde_json::{json, Value};

use crate::kernel::shared::{host_handler, HostRequestHandlers};

pub const AGENT_MESSAGE_CUSTOM_TYPE: &str = "agent_message";
pub const AGENT_MESSAGE_RECEIVED_PREVIEW_LABEL: &str = "Agent message received";
pub const AGENT_MESSAGE_SOURCE: &str = "agent_message";
pub const AGENT_MESSAGE_ID_PREFIX: &str = "agentmsg_";
pub const DEFAULT_AGENT_MESSAGE_MAX_CHARS: usize = 16_384;
pub const DEFAULT_AGENT_MESSAGE_MAX_PENDING_PER_SESSION: usize = 20;
pub const DEFAULT_AGENT_MESSAGE_RATE_LIMIT_CAPACITY: usize = 3;
pub const DEFAULT_AGENT_MESSAGE_RATE_LIMIT_REFILL_MS: u64 = 1_000;
pub const AGENT_REPLY_CUSTOM_TYPE: &str = "agent_reply";
pub const AGENT_REPLY_OWED_CUSTOM_TYPE: &str = "agent_reply_owed";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentFamilyRelationship {
  Parent,
  Child,
}

impl std::fmt::Display for AgentFamilyRelationship {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter.write_str(self.as_str())
  }
}

impl AgentFamilyRelationship {
  #[must_use]
  pub fn as_str(&self) -> &'static str {
    match self {
      AgentFamilyRelationship::Parent => "parent",
      AgentFamilyRelationship::Child => "child",
    }
  }

  #[must_use]
  pub fn parse(value: &str) -> Option<Self> {
    match value {
      "parent" => Some(AgentFamilyRelationship::Parent),
      "child" => Some(AgentFamilyRelationship::Child),
      _ => None,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentMessageDeliveryStatus {
  Delivered,
  Queued,
}

impl AgentMessageDeliveryStatus {
  #[must_use]
  pub fn as_str(&self) -> &'static str {
    match self {
      AgentMessageDeliveryStatus::Delivered => "delivered",
      AgentMessageDeliveryStatus::Queued => "queued",
    }
  }
}

#[derive(Debug, Clone)]
pub struct AgentMessageSendInput {
  pub target: String,
  pub message: String,
  pub receiver_role: Option<AgentFamilyRelationship>,
  pub audience: AgentMessageAudience,
}

impl AgentMessageSendInput {
  #[must_use]
  pub fn family(
    target: String,
    message: String,
    receiver_role: Option<AgentFamilyRelationship>,
  ) -> Self {
    Self {
      target,
      message,
      receiver_role,
      audience: AgentMessageAudience::Family,
    }
  }

  #[must_use]
  pub fn peer(target: String, message: String) -> Self {
    Self {
      target,
      message,
      receiver_role: None,
      audience: AgentMessageAudience::Peer,
    }
  }
}

#[derive(Debug, Clone)]
pub struct AgentMessageReceipt {
  pub id: String,
  pub target: String,
  pub target_session_id: Option<String>,
  pub target_session_name: Option<String>,
  pub target_runtime_kind: Option<String>,
  pub message: String,
  pub delivery_status: AgentMessageDeliveryStatus,
  pub delivery_mode: Option<&'static str>,
  pub receiver_role: Option<AgentFamilyRelationship>,
  pub delivered_at: Option<String>,
  pub queued_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentFamilyMember {
  pub relationship: AgentFamilyRelationship,
  pub id: String,
  pub name: Option<String>,
  pub aliases: Vec<String>,
  pub path: Option<String>,
}

impl AgentFamilyMember {
  #[must_use]
  pub fn member_name(&self) -> &str {
    self.name.as_deref().unwrap_or(&self.id)
  }

  fn matches_selector(&self, selector: &str) -> bool {
    self.member_name() == selector
      || self.id == selector
      || self.aliases.iter().any(|alias| alias == selector)
      || self.path.as_deref() == Some(selector)
  }
}

pub trait AgentMessageController: Send + Sync {
  fn family(&self) -> impl Future<Output = anyhow::Result<Vec<AgentFamilyMember>>> + Send;
  fn send_agent_message(
    &self,
    input: AgentMessageSendInput,
  ) -> impl Future<Output = anyhow::Result<AgentMessageReceipt>> + Send;
}

#[derive(Debug, Clone)]
pub struct AgentMessagePromptPayload {
  pub message: String,
  pub sender_name: String,
  pub from: Kin,
}

#[must_use]
pub fn create_agent_session_message_id() -> String {
  format!("{AGENT_MESSAGE_ID_PREFIX}{}", uuid::Uuid::new_v4())
}

/// # Errors
pub fn normalize_agent_session_message(message: &str) -> anyhow::Result<String> {
  normalize_agent_session_message_limited(message, DEFAULT_AGENT_MESSAGE_MAX_CHARS)
}

/// # Errors
pub fn normalize_agent_session_message_limited(
  message: &str,
  max_chars: usize,
) -> anyhow::Result<String> {
  let trimmed = message.trim();
  if trimmed.is_empty() {
    anyhow::bail!("Agent session message cannot be empty");
  }
  if trimmed.chars().count() > max_chars {
    anyhow::bail!(
      "Agent session message is too long: {} chars exceeds {max_chars}",
      trimmed.chars().count()
    );
  }
  Ok(trimmed.to_string())
}

/// # Errors
pub fn assert_direct_agent_message_target(target: &str) -> anyhow::Result<String> {
  let normalized = target.trim();
  if normalized.is_empty() {
    anyhow::bail!("Agent message target cannot be empty");
  }
  if normalized == "*"
    || normalized.eq_ignore_ascii_case("all")
    || normalized.eq_ignore_ascii_case("broadcast")
  {
    anyhow::bail!("Broadcast agent messaging is not supported");
  }
  Ok(normalized.to_string())
}

/// # Errors
pub fn assert_agent_message_queue_capacity(
  unfinished_action_count: usize,
  max_pending: usize,
) -> anyhow::Result<()> {
  if unfinished_action_count >= max_pending {
    anyhow::bail!(
            "Target session has too many pending messages: {unfinished_action_count} unfinished, limit is {max_pending}"
        );
  }
  Ok(())
}

pub(crate) fn sanitize_message_header_value(value: &str) -> String {
  let mut out = String::with_capacity(value.len());
  let mut pending_space = false;
  for char in value.chars() {
    let delimiter = char.is_whitespace() || matches!(char, ',' | ':' | '[' | ']');
    if delimiter {
      pending_space = true;
    } else {
      if pending_space && !out.is_empty() {
        out.push(' ');
      }
      pending_space = false;
      out.push(char);
    }
  }
  out
}

fn header_name(name: &str) -> String {
  let sanitized = sanitize_message_header_value(name);
  if sanitized.is_empty() {
    "unknown".to_string()
  } else {
    sanitized
  }
}

#[must_use]
pub fn agent_session_message_report(payload: &AgentMessagePromptPayload) -> Report {
  Report::AgentMessage {
    from: payload.from,
    name: header_name(&payload.sender_name),
  }
}

#[must_use]
pub fn create_agent_reply_prompt(from: &str, answer: &str) -> String {
  format!("[agent-reply from {}]\n\n{answer}", header_name(from))
}

#[derive(Debug, Clone)]
pub struct AgentSessionMessageRowPayload<'a> {
  pub id: &'a str,
  pub prompt: &'a str,
  pub message: &'a str,
  pub from: &'a Value,
  pub from_kin: Kin,
  pub target: Option<&'a Value>,
  pub timestamp: u64,
}

#[must_use]
pub fn create_agent_session_message_row(payload: &AgentSessionMessageRowPayload<'_>) -> Value {
  let mut details = serde_json::Map::new();
  details.insert("id".to_string(), json!(payload.id));
  details.insert("message".to_string(), json!(payload.message));
  details.insert("from".to_string(), payload.from.clone());
  match payload.from_kin {
    Kin::Parent => {
      details.insert("fromRelationship".to_string(), json!("parent"));
    }
    Kin::Child => {
      details.insert("fromRelationship".to_string(), json!("child"));
    }
    Kin::Peer => {
      details.insert("fromRelationship".to_string(), json!("peer"));
    }
    Kin::User => {}
  }
  if let Some(target) = payload.target {
    details.insert("target".to_string(), target.clone());
  }
  json!({
      "role": "custom",
      "customType": AGENT_MESSAGE_CUSTOM_TYPE,
      "content": payload.prompt,
      "display": true,
      "details": Value::Object(details),
      "timestamp": payload.timestamp,
  })
}

fn receipt_target_value(receipt: &AgentMessageReceipt) -> Value {
  let mut target = json!({
      "activeSessionId": receipt.target,
      "sessionId": receipt.target_session_id.as_deref().unwrap_or_default(),
  });
  if let Some(name) = receipt
    .target_session_name
    .as_deref()
    .filter(|name| !name.is_empty())
  {
    target["sessionName"] = json!(name);
  }
  if let Some(kind) = receipt
    .target_runtime_kind
    .as_deref()
    .filter(|kind| !kind.is_empty())
  {
    target["runtimeKind"] = json!(kind);
  }
  target
}

fn receipt_value(receipt: &AgentMessageReceipt) -> Value {
  json!({
      "id": receipt.id,
      "source": AGENT_MESSAGE_SOURCE,
      "target": receipt_target_value(receipt),
      "message": receipt.message,
      "deliveryStatus": receipt.delivery_status.as_str(),
      "deliveredAt": receipt.delivered_at,
      "queuedAt": receipt.queued_at,
      "deliveryMode": receipt.delivery_mode,
      "receiverRole": receipt.receiver_role.map(|role| role.as_str()),
  })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentMessageReceiver {
  Parent,
  Child { selector: String },
}

/// # Errors
pub fn parse_receiver(data: &Value) -> anyhow::Result<AgentMessageReceiver> {
  let role = data
        .get("receiver_role")
        .filter(|value| !value.is_null())
        .map(|value| {
            value
                .as_str()
                .and_then(AgentFamilyRelationship::parse)
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "agent_message.send receiver_role must be \"parent\" or \"child\"; agents message only their parent and their own children"
                    )
                })
        })
        .transpose()?;
  let receiver_name = data.get("receiver_name").filter(|value| !value.is_null());
  if role == Some(AgentFamilyRelationship::Parent) {
    if receiver_name.is_some() {
      anyhow::bail!("agent_message.send receiver_name must be omitted for parent messages");
    }
    return Ok(AgentMessageReceiver::Parent);
  }
  match receiver_name
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        Some(selector) => Ok(AgentMessageReceiver::Child {
            selector: selector.to_string(),
        }),
        None => anyhow::bail!(
            "agent_message.send needs receiver_role=\"parent\" or receiver_name (one of your children: its name, id, or parent/child path)"
        ),
    }
}

/// # Errors
pub fn resolve_receiver(
  family: Vec<AgentFamilyMember>,
  receiver: &AgentMessageReceiver,
) -> anyhow::Result<AgentFamilyMember> {
  let mut matches: Vec<AgentFamilyMember> = family
    .into_iter()
    .filter(|member| match receiver {
      AgentMessageReceiver::Parent => member.relationship == AgentFamilyRelationship::Parent,
      AgentMessageReceiver::Child { selector } => {
        member.relationship == AgentFamilyRelationship::Child && member.matches_selector(selector)
      }
    })
    .collect();
  if matches.len() == 1 {
    return Ok(matches.remove(0));
  }
  let none = matches.is_empty();
  Err(match receiver {
        AgentMessageReceiver::Parent => anyhow::anyhow!("This agent has no parent to message"),
        AgentMessageReceiver::Child { selector } if none => anyhow::anyhow!(
            "No child of this agent matches \"{selector}\"; agents message only their parent and their own children"
        ),
        AgentMessageReceiver::Child { selector } => {
            let candidates: Vec<&str> = matches.iter().map(|member| member.id.as_str()).collect();
            anyhow::anyhow!(
                "Child selector \"{selector}\" is ambiguous; address one by id: {}",
                candidates.join(", ")
            )
        }
    })
}

pub fn register_agent_message_host_handlers<C: AgentMessageController + 'static>(
  controller: std::sync::Arc<C>,
  handlers: &mut HostRequestHandlers,
) {
  handlers.register(
        "agent_message.list_agents",
        host_handler(|_payload| {
            Box::pin(async {
                Err(anyhow::anyhow!(
                    "agent_message.list_agents was removed; the family roster now lives in agent_observe.list_agents(). Restart the Python kernel to load the current skills, then call await agent_observe.list_agents()."
                ))
            })
        }),
    );
  let send_controller = std::sync::Arc::clone(&controller);
  handlers.register(
        "agent_message.send",
        host_handler(move |payload| {
            let controller = std::sync::Arc::clone(&send_controller);
            Box::pin(async move {
                let data = payload.data;
                let message = normalized_message_field(&data, "agent_message.send")?;
                if let Some(target) = data.get("target").and_then(Value::as_str) {
                    if target != "all" {
                        return Err(anyhow::anyhow!(
                            "positional agent_message.send targets are not supported; use receiver_role and receiver_name"
                        ));
                    }
                    if data.get("receiver_role").is_some() || data.get("receiver_name").is_some() {
                        return Err(anyhow::anyhow!(
                            "agent_message.send broadcast cannot be combined with receiver_role/receiver_name"
                        ));
                    }
                    let children: Vec<AgentFamilyMember> = controller
                        .family()
                        .await?
                        .into_iter()
                        .filter(|member| member.relationship == AgentFamilyRelationship::Child)
                        .collect();
                    let mut receipts = Vec::with_capacity(children.len());
                    for member in children {
                        let result = controller
                            .send_agent_message(AgentMessageSendInput::family(
                                member.id.clone(),
                                message.clone(),
                                Some(member.relationship),
                            ))
                            .await;
                        receipts.push(match result {
                            Ok(receipt) => receipt_value(&receipt),
                            Err(error) => json!({
                                "target": member.id,
                                "error": error.to_string(),
                            }),
                        });
                    }
                    return Ok(json!({ "receipts": receipts }));
                }
                let receiver = parse_receiver(&data)?;
                let family = controller.family().await?;
                let member = resolve_receiver(family, &receiver)?;
                let receipt = controller
                    .send_agent_message(AgentMessageSendInput::family(
                        member.id,
                        message,
                        Some(member.relationship),
                    ))
                    .await?;
                Ok(receipt_value(&receipt))
            })
        }),
    );
  let peer_controller = controller;
  handlers.register(
    "agent_message.send_peer",
    host_handler(move |payload| {
      let controller = std::sync::Arc::clone(&peer_controller);
      Box::pin(async move {
        let data = payload.data;
        let target = data
          .get("target")
          .and_then(Value::as_str)
          .unwrap_or_default();
        let target = assert_direct_agent_message_target(target)?;
        let message = normalized_message_field(&data, "agent_message.send_peer")?;
        let receipt = controller
          .send_agent_message(AgentMessageSendInput::peer(target, message))
          .await?;
        Ok(receipt_value(&receipt))
      })
    }),
  );
}

fn normalized_message_field(data: &Value, command: &str) -> anyhow::Result<String> {
  let Some(message) = data.get("message").and_then(Value::as_str) else {
    return Err(anyhow::anyhow!("{command} message must be a string"));
  };
  normalize_agent_session_message(message)
}

mod observe;
pub use observe::{
  create_agent_observe_message_preview, normalize_observe_limit, normalize_observe_max_chars,
  register_agent_observe_host_handlers, AgentFamilyStatus, AgentObserveActivity,
  AgentObserveController, AgentObserveMessagePreview, AgentObserveSummary, AgentPeerSummary,
};

#[cfg(test)]
mod tests;
