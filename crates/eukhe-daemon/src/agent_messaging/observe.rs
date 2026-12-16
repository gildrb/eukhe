//! The `agent_observe.*` controller (moved with its concern): message
//! previews and full session summaries from the supervisor, the parent
//! and children roster derivation, and the preview text helpers.
use super::family::family_of;
use super::{
    json, row_routing_id, row_str, AgentFamilyRelationship, AgentFamilyStatus,
    AgentObserveActivity, AgentObserveController, AgentObserveMessagePreview, AgentObserveSummary,
    AgentPeerSummary, Arc, FamilyIdentity, FamilyRoster, SupervisorLink, Value,
};

/// `agent_observe.*` controller for daemon workers: message previews and
/// full session summaries from the supervisor. The roster this controller
/// reports is the caller's parent and own children plus the caller's own
/// row, derived from the same durable parent edges `agent_message.send`
/// resolves through; a `list_agents()` never shows a sibling or another
/// tree, and a relationship label never claims an edge the recorded
/// topology lacks.
pub(crate) struct LinkAgentObserveController {
    link: Arc<SupervisorLink>,
    /// This worker's live active session id (the family-scope anchor).
    active_session_id: String,
    /// The worker's supervisor token; `None` for a headless session, which
    /// has no authenticated worker identity and therefore no peer list.
    worker_token: Option<String>,
    /// This worker's own session summary, pushed at create and rename
    /// (the durable identity the edge classification reads).
    own_summary: Arc<std::sync::Mutex<Option<Value>>>,
    /// This session's resident RLM children (the registry join for Child
    /// rows the roster may not list).
    children: Option<Arc<crate::rlm_children::SupervisorChildSessions>>,
}

impl LinkAgentObserveController {
    pub(crate) fn new(
        link: Arc<SupervisorLink>,
        active_session_id: String,
        worker_token: Option<String>,
        own_summary: Arc<std::sync::Mutex<Option<Value>>>,
        children: Option<Arc<crate::rlm_children::SupervisorChildSessions>>,
    ) -> Self {
        LinkAgentObserveController {
            link,
            active_session_id,
            worker_token,
            own_summary,
            children,
        }
    }
}

impl AgentObserveController for LinkAgentObserveController {
    async fn list_agents(&self) -> anyhow::Result<Vec<AgentObserveSummary>> {
        let FamilyRoster {
            sessions,
            identity,
            children,
        } = FamilyRoster::read(
            &self.link,
            /*worker_token*/ None,
            std::time::Duration::from_secs(30),
            &self.own_summary,
            &self.active_session_id,
            self.children.as_deref(),
        )
        .await?;
        Ok(summaries_from_roster(&sessions, &identity, &children))
    }

    async fn list_peers(&self) -> anyhow::Result<Vec<AgentPeerSummary>> {
        // Peer discovery is authenticated by the worker token. A headless
        // session has no worker identity, so it has no peers to list.
        let Some(token) = self.worker_token.as_deref() else {
            return Ok(Vec::new());
        };
        let data = self
            .link
            .request_success(
                json!({
                    "type": "list_agent_peers",
                    "workerToken": token,
                }),
                std::time::Duration::from_secs(30),
            )
            .await?;
        let rows = data
            .get("peers")
            .and_then(Value::as_array)
            .map_or_default(Vec::as_slice);
        Ok(rows
            .iter()
            .filter_map(|row| peer_summary_from_row(row, &self.active_session_id))
            .collect())
    }

    async fn get_agent(&self, target: &str) -> anyhow::Result<Option<AgentObserveSummary>> {
        Ok(self.list_agents().await?.into_iter().find(|summary| {
            summary.active_session_id.as_deref() == Some(target)
                || summary.session_id == target
                || summary.session_name.as_deref() == Some(target)
        }))
    }

    async fn recent_messages(
        &self,
        target: &str,
        limit: usize,
        max_chars: usize,
    ) -> anyhow::Result<Vec<AgentObserveMessagePreview>> {
        let data = self
            .link
            .request_success(
                json!({
                    "type": "get_messages",
                    "activeSessionId": target,
                }),
                std::time::Duration::from_secs(30),
            )
            .await?;
        let messages = data
            .get("messages")
            .and_then(Value::as_array)
            .map_or_default(Vec::as_slice);
        let total = messages.len();
        let start = total.saturating_sub(limit);
        let mut previews = Vec::with_capacity(total - start);
        for (index, message) in messages.iter().enumerate().skip(start) {
            let mut text = message_preview_text(message);
            let cutoff = text.char_indices().nth(max_chars);
            if let Some((end, _)) = cutoff {
                text.truncate(end);
            }
            previews.push(AgentObserveMessagePreview {
                index,
                role: message
                    .get("role")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                timestamp: message.get("timestamp").and_then(Value::as_u64),
                text,
                truncated: cutoff.is_some(),
                tool_calls: Vec::new(),
                custom_type: message
                    .get("customType")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            });
        }
        Ok(previews)
    }
}

/// Flatten the supervisor's roster rows into observation summaries of the
/// caller's reach: the caller's own row (`isCurrent`), its parent, and its
/// own children — and nothing else. The relationship of each row derives
/// from the recorded durable edges ([`family_of`], the same
/// classification `agent_message.send` resolves through), never from the
/// row's runtime kind alone. Rows keep the roster order.
pub(super) fn summaries_from_roster(
    sessions: &[Value],
    identity: &FamilyIdentity,
    children: &[crate::rlm_children::RlmChildIdentity],
) -> Vec<AgentObserveSummary> {
    let family = family_of(sessions, identity, |row| {
        // Observation joins only on live ids, not the durable aliases a
        // send can resolve after worker replacement.
        row_routing_id(row)
            .is_some_and(|id| children.iter().any(|child| child.active_session_id == id))
    });
    let mut selected: Vec<(usize, Option<AgentFamilyRelationship>)> = family
        .members
        .iter()
        .map(|member| (member.index, Some(member.relationship)))
        .chain(family.own_index.map(|index| (index, None)))
        .collect();
    selected.sort_by_key(|(index, _)| *index);
    selected
        .into_iter()
        .filter_map(|(index, relationship)| {
            let session = &sessions[index];
            let active_session_id = session
                .get("activeSessionId")
                .or_else(|| session.get("id"))
                .and_then(Value::as_str)
                .map(str::to_string)?;
            let is_current = relationship.is_none();
            let runtime_kind = session
                .get("runtimeKind")
                .and_then(Value::as_str)
                .unwrap_or("top-level")
                .to_string();
            let queued = session
                .get("sessionActions")
                .and_then(|actions| actions.get("queuedCount"))
                .and_then(Value::as_u64)
                .unwrap_or_default() as usize;
            let is_streaming = session
                .get("isStreaming")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let is_compacting = session
                .get("isCompacting")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let is_session_active = session
                .get("isSessionActive")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let is_running_tools = session
                .get("isRunningTools")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let attached_clients = session
                .get("attachedClients")
                .and_then(Value::as_u64)
                .unwrap_or_default() as usize;
            // TS #2493 `classifyAgentStatus`: residency is the row's LIVE
            // `activeSessionId` — the `all: true` roster also carries
            // passivated ledger children (the stop strips the live id and
            // keys the durable session under `id`), which are INACTIVE
            // family members (TS `resident: !!summary.activeSessionId`),
            // never live quiet sessions.
            let has_live_session = session
                .get("activeSessionId")
                .and_then(Value::as_str)
                .is_some();
            // A resident session's family status is the busy verdict
            // (`activity === "working" || isSessionActive`) split into
            // `running`/`idle`; `inactive` names only rows with no
            // resident session. A session whose subagents still run
            // reports `activity: "working"`, so it counts as running.
            let status = if !has_live_session {
                AgentFamilyStatus::Inactive
            } else if session.get("activity").and_then(Value::as_str) == Some("working")
                || is_session_active
            {
                AgentFamilyStatus::Running
            } else {
                AgentFamilyStatus::Idle
            };
            // TS #2493 `createAgentObserveSummary`: the live activity is
            // its own axis (streaming tool work, streaming model work,
            // compaction, queued/accepted work, an attached human, or
            // quiet). The row's `isSessionActive` covers the session's own
            // work; delegated child work is not a roster-row field.
            let activity = if is_streaming && is_running_tools {
                AgentObserveActivity::Tool
            } else if is_streaming {
                AgentObserveActivity::Model
            } else if is_compacting {
                AgentObserveActivity::Compacting
            } else if is_session_active {
                AgentObserveActivity::Busy
            } else if attached_clients > 0 {
                AgentObserveActivity::User
            } else {
                AgentObserveActivity::Idle
            };
            Some(AgentObserveSummary {
                active_session_id: Some(active_session_id),
                session_id: session
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                session_name: row_str(session, "sessionName").map(str::to_owned),
                relationship,
                runtime_kind: Some(runtime_kind),
                status,
                activity: has_live_session.then_some(activity),
                is_current,
                is_streaming,
                is_compacting,
                attached_clients,
                queued_count: queued,
                is_session_active,
                note: row_str(session, "note").map(str::to_string),
            })
        })
        .collect()
}

/// One peer row from the live roster, excluding the caller itself and rows
/// without a live session address.
fn peer_summary_from_row(row: &Value, own_active_session_id: &str) -> Option<AgentPeerSummary> {
    let active_session_id = row_str(row, "activeSessionId")?;
    if active_session_id == own_active_session_id {
        return None;
    }
    Some(AgentPeerSummary {
        active_session_id: active_session_id.to_string(),
        session_id: row_str(row, "sessionId")
            .unwrap_or(active_session_id)
            .to_string(),
        session_name: row_str(row, "sessionName").map(str::to_owned),
        first_message: row_str(row, "firstMessage").map(str::to_owned),
        cwd: row_str(row, "cwd").unwrap_or_default().to_string(),
        runtime_kind: row_str(row, "runtimeKind")
            .unwrap_or("top-level")
            .to_string(),
        status: row_str(row, "status")
            .and_then(AgentFamilyStatus::parse)
            .unwrap_or(AgentFamilyStatus::Idle),
        is_streaming: row
            .get("isStreaming")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        unfinished_action_count: row
            .get("unfinishedActionCount")
            .and_then(Value::as_u64)
            .unwrap_or_default() as usize,
        model: row_str(row, "model").map(str::to_owned),
        thinking_level: row_str(row, "thinkingLevel").map(str::to_owned),
        modified: row.get("modified").and_then(Value::as_u64),
        message_count: row.get("messageCount").and_then(Value::as_u64),
    })
}

/// Concatenate a stored message's content into preview text.
fn message_preview_text(message: &Value) -> String {
    match message.get("content") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect(),
        _ => String::new(),
    }
}
