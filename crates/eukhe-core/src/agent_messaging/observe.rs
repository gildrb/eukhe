//! The agent-observe half (TS `agent-observe.ts`): the family status and
//! activity enums, the observe summary and preview types, the controller
//! trait, the limit clamps, and the host-handler registration.
use super::{host_handler, json, AgentFamilyRelationship, Future, HostRequestHandlers, Value};

/// the agent has work in flight, `idle` for a resident-but-quiet session,
/// `inactive` for a family member with no live session in this daemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentFamilyStatus {
    Running,
    Idle,
    Inactive,
}

impl AgentFamilyStatus {
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            AgentFamilyStatus::Running => "running",
            AgentFamilyStatus::Idle => "idle",
            AgentFamilyStatus::Inactive => "inactive",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "running" => Some(Self::Running),
            "idle" => Some(Self::Idle),
            "inactive" => Some(Self::Inactive),
            _ => None,
        }
    }
}

/// What a resident session is doing right now (TS #2493
/// `AgentObserveActivity`): a separate axis from the family lifecycle in
/// [`AgentFamilyStatus`], absent for members with no live session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentObserveActivity {
    Tool,
    Model,
    Compacting,
    Busy,
    User,
    Idle,
}

impl AgentObserveActivity {
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            AgentObserveActivity::Tool => "tool",
            AgentObserveActivity::Model => "model",
            AgentObserveActivity::Compacting => "compacting",
            AgentObserveActivity::Busy => "busy",
            AgentObserveActivity::User => "user",
            AgentObserveActivity::Idle => "idle",
        }
    }
}

/// One roster row / agent summary.
#[derive(Debug, Clone)]
// The mirrored TS API shape is deliberate (the booleans are the
// product's own surface, not a refactor target).
#[allow(clippy::struct_excessive_bools)]
pub struct AgentObserveSummary {
    pub active_session_id: Option<String>,
    pub session_id: String,
    pub session_name: Option<String>,
    pub relationship: Option<AgentFamilyRelationship>,
    pub runtime_kind: Option<String>,
    pub status: AgentFamilyStatus,
    /// The live activity of a resident session; `None` for family members
    /// with no live session in this daemon (TS marks the field absent).
    pub activity: Option<AgentObserveActivity>,
    pub is_current: bool,
    pub is_streaming: bool,
    pub is_compacting: bool,
    pub attached_clients: usize,
    pub queued_count: usize,
    pub is_session_active: bool,
    /// The agent's one-line roster note (its latest report or progress
    /// note, else its task); emitted as `note` when present.
    pub note: Option<String>,
}

impl AgentObserveSummary {
    pub(super) fn to_value(&self) -> Value {
        let mut row = json!({
            "activeSessionId": self.active_session_id,
            "sessionId": self.session_id,
            "sessionName": self.session_name,
            "relationship": self.relationship.map(|r| r.as_str()),
            "runtimeKind": self.runtime_kind,
            "status": self.status.as_str(),
            "isCurrent": self.is_current,
            "isStreaming": self.is_streaming,
            "isCompacting": self.is_compacting,
            "attachedClients": self.attached_clients,
            "queuedCount": self.queued_count,
            "isSessionActive": self.is_session_active,
        });
        if let Some(note) = &self.note {
            row["note"] = json!(note);
        }
        if let Some(activity) = self.activity {
            row["activity"] = json!(activity.as_str());
        }
        row
    }
}

/// One other live session returned by peer discovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentPeerSummary {
    pub active_session_id: String,
    pub session_id: String,
    pub session_name: Option<String>,
    pub first_message: Option<String>,
    pub cwd: String,
    pub runtime_kind: String,
    pub status: AgentFamilyStatus,
    pub is_streaming: bool,
    pub unfinished_action_count: usize,
    pub model: Option<String>,
    pub thinking_level: Option<String>,
    pub modified: Option<u64>,
    pub message_count: Option<u64>,
}

impl AgentPeerSummary {
    pub(super) fn to_value(&self) -> Value {
        let mut row = json!({
            "activeSessionId": self.active_session_id,
            "sessionId": self.session_id,
            "cwd": self.cwd,
            "runtimeKind": self.runtime_kind,
            "status": self.status.as_str(),
            "isStreaming": self.is_streaming,
            "unfinishedActionCount": self.unfinished_action_count,
        });
        if let Some(name) = &self.session_name {
            row["sessionName"] = json!(name);
        }
        if let Some(first_message) = &self.first_message {
            row["firstMessage"] = json!(first_message);
        }
        if let Some(model) = &self.model {
            row["model"] = json!(model);
        }
        if let Some(thinking_level) = &self.thinking_level {
            row["thinkingLevel"] = json!(thinking_level);
        }
        if let Some(modified) = self.modified {
            row["modified"] = json!(modified);
        }
        if let Some(message_count) = self.message_count {
            row["messageCount"] = json!(message_count);
        }
        row
    }
}

/// One bounded message preview.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AgentObserveMessagePreview {
    pub index: usize,
    pub role: String,
    pub timestamp: Option<u64>,
    pub text: String,
    pub truncated: bool,
    pub tool_calls: Vec<String>,
    pub custom_type: Option<String>,
}

/// The controller the daemon supplies for `agent_observe.*` requests.
pub trait AgentObserveController: Send + Sync {
    fn list_agents(&self) -> impl Future<Output = anyhow::Result<Vec<AgentObserveSummary>>> + Send;
    /// Other live running sessions addressable as peers (never this session).
    fn list_peers(&self) -> impl Future<Output = anyhow::Result<Vec<AgentPeerSummary>>> + Send;
    fn get_agent(
        &self,
        target: &str,
    ) -> impl Future<Output = anyhow::Result<Option<AgentObserveSummary>>> + Send;
    fn recent_messages(
        &self,
        target: &str,
        limit: usize,
        max_chars: usize,
    ) -> impl Future<Output = anyhow::Result<Vec<AgentObserveMessagePreview>>> + Send;
}

/// Clamp an observe limit (default 8, range 1..=50).
///
/// # Errors
///
/// Returns an error when the limit falls outside 1..=50.
pub fn normalize_observe_limit(limit: Option<u64>) -> anyhow::Result<usize> {
    clamp_integer(limit.unwrap_or(8), 1, 50, "agent_observe limit")
}

/// Clamp an observe preview width (default 800, range 80..=2000).
///
/// # Errors
///
/// Returns an error when the width falls outside 80..=2000.
pub fn normalize_observe_max_chars(max_chars: Option<u64>) -> anyhow::Result<usize> {
    clamp_integer(
        max_chars.unwrap_or(800),
        80,
        2_000,
        "agent_observe max_chars",
    )
}

fn clamp_integer(value: u64, min: u64, max: u64, label: &str) -> anyhow::Result<usize> {
    if !(min..=max).contains(&value) {
        anyhow::bail!("{label} must be between {min} and {max}");
    }
    Ok(value as usize)
}

fn optional_integer(value: Option<&Value>, label: &str) -> anyhow::Result<Option<u64>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .ok_or_else(|| anyhow::anyhow!("{label} must be an integer when provided"))
            .map(Some),
    }
}

/// Build one preview from a session message.
#[must_use]
pub fn create_agent_observe_message_preview(
    message: &eukhe_types::session::AgentMessage,
    index: usize,
    max_chars: usize,
) -> AgentObserveMessagePreview {
    use eukhe_types::ai::AssistantContentBlock;
    use eukhe_types::session::AgentMessage;

    let mut text = String::new();
    let mut remaining = max_chars;
    let mut truncated = false;
    let mut tool_calls = Vec::new();
    let mut append = |part: &str| {
        for ch in part.chars() {
            if remaining == 0 {
                truncated = true;
                break;
            }
            text.push(ch);
            remaining -= 1;
        }
    };
    let (role, timestamp, custom_type) = match message {
        AgentMessage::User(message) => {
            user_content_text(&message.content, append);
            ("user", message.timestamp, None)
        }
        AgentMessage::Assistant(message) => {
            // Tool names still belong to the preview after its text fills.
            for block in &message.content {
                match block {
                    AssistantContentBlock::Text(block) => append(&block.text),
                    AssistantContentBlock::Thinking(block) => append(&block.thinking),
                    AssistantContentBlock::ToolCall(call) => tool_calls.push(call.name.clone()),
                }
            }
            ("assistant", message.timestamp, None)
        }
        AgentMessage::ToolResult(message) => {
            blocks_text(&message.content).for_each(append);
            ("toolResult", message.timestamp, None)
        }
        AgentMessage::BashExecution(message) => {
            append(&message.command);
            if !message.command.is_empty() && !message.output.is_empty() {
                append("\n");
            }
            append(&message.output);
            ("bashExecution", message.timestamp, None)
        }
        AgentMessage::Custom(message) => {
            user_content_text(&message.content, append);
            (
                "custom",
                message.timestamp,
                Some(message.custom_type.clone()),
            )
        }
        AgentMessage::BranchSummary(message) => {
            append(&message.summary);
            ("branchSummary", message.timestamp, None)
        }
        AgentMessage::CompactionSummary(message) => {
            append(&message.summary);
            ("compactionSummary", message.timestamp, None)
        }
    };
    AgentObserveMessagePreview {
        index,
        role: role.to_string(),
        timestamp: Some(timestamp),
        text,
        truncated,
        tool_calls,
        custom_type,
    }
}

fn user_content_text(content: &eukhe_types::ai::UserContent, mut append: impl FnMut(&str)) {
    match content {
        eukhe_types::ai::UserContent::Text(text) => append(text),
        eukhe_types::ai::UserContent::Blocks(blocks) => blocks_text(blocks).for_each(append),
    }
}

fn blocks_text(blocks: &[eukhe_types::ai::UserContentBlock]) -> impl Iterator<Item = &str> {
    blocks.iter().filter_map(|block| match block {
        eukhe_types::ai::UserContentBlock::Text(text) => Some(&*text.text),
        eukhe_types::ai::UserContentBlock::Image(_) | eukhe_types::ai::UserContentBlock::Raw(_) => {
            None
        }
    })
}

fn preview_value(preview: &AgentObserveMessagePreview) -> Value {
    json!({
        "index": preview.index,
        "role": preview.role,
        "timestamp": preview.timestamp,
        "text": preview.text,
        "truncated": preview.truncated,
        "toolCalls": if preview.tool_calls.is_empty() { Value::Null } else { json!(preview.tool_calls) },
        "customType": preview.custom_type,
    })
}

/// Register `agent_observe.*` handlers onto a handler map.
pub fn register_agent_observe_host_handlers<C: AgentObserveController + 'static>(
    controller: std::sync::Arc<C>,
    handlers: &mut HostRequestHandlers,
) {
    handlers.register(
        "agent_observe.list",
        host_handler({
            let controller = std::sync::Arc::clone(&controller);
            move |_payload| {
                let controller = std::sync::Arc::clone(&controller);
                Box::pin(async move {
                    let agents = controller.list_agents().await?;
                    Ok(json!({
                        "agents": agents.iter().map(AgentObserveSummary::to_value).collect::<Vec<_>>(),
                    }))
                })
            }
        }),
    );
    handlers.register(
        "agent_observe.list_peers",
        host_handler({
            let controller = std::sync::Arc::clone(&controller);
            move |_payload| {
                let controller = std::sync::Arc::clone(&controller);
                Box::pin(async move {
                    let peers = controller.list_peers().await?;
                    Ok(json!({
                        "peers": peers.iter().map(AgentPeerSummary::to_value).collect::<Vec<_>>(),
                    }))
                })
            }
        }),
    );
    handlers.register(
        "agent_observe.get",
        host_handler({
            let controller = std::sync::Arc::clone(&controller);
            move |payload| {
                let controller = std::sync::Arc::clone(&controller);
                Box::pin(async move {
                    let Some(target) = payload.data.get("target").and_then(Value::as_str) else {
                        return Err(anyhow::anyhow!("agent_observe.get target must be a string"));
                    };
                    let Some(agent) = controller.get_agent(target).await? else {
                        anyhow::bail!("agent {target} is not reachable");
                    };
                    Ok(json!({ "agent": agent.to_value() }))
                })
            }
        }),
    );
    handlers.register(
        "agent_observe.recent",
        host_handler(move |payload| {
            let controller = std::sync::Arc::clone(&controller);
            Box::pin(async move {
                let Some(target) = payload.data.get("target").and_then(Value::as_str) else {
                    return Err(anyhow::anyhow!(
                        "agent_observe.recent target must be a string"
                    ));
                };
                let limit =
                    optional_integer(payload.data.get("limit"), "agent_observe.recent limit")?;
                let max_chars = optional_integer(
                    payload
                        .data
                        .get("max_chars")
                        .or_else(|| payload.data.get("maxChars")),
                    "agent_observe.recent max_chars",
                )?;
                let messages = controller
                    .recent_messages(
                        target,
                        normalize_observe_limit(limit)?,
                        normalize_observe_max_chars(max_chars)?,
                    )
                    .await?;
                Ok(json!({
                    "messages": messages.iter().map(preview_value).collect::<Vec<_>>(),
                }))
            })
        }),
    );
}
