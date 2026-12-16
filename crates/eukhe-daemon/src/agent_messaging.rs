//! Kernel `agent_message`/`agent_observe` controllers for daemon workers:
//! the supervisor-link family roster, worker-to-worker direct peer delivery
//! (thin-supervisor stage 3) with the supervisor-routed fallback, and the
//! wire receipt mapping.

use std::path::Path;
use std::sync::Arc;

use serde_json::{json, Value};

use eukhe_core::agent_messaging::{
    AgentFamilyMember, AgentFamilyRelationship, AgentFamilyStatus, AgentMessageController,
    AgentMessageDeliveryStatus, AgentMessageReceipt, AgentMessageSendInput, AgentObserveActivity,
    AgentObserveController, AgentObserveMessagePreview, AgentObserveSummary, AgentPeerSummary,
};

use crate::supervisor_link::SupervisorLink;

// ---------------------------------------------------------------------------
// Supervisor-link controllers (kernel agent_message/agent_observe bridges)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Durable family edges (the nuclear-family classification)
// ---------------------------------------------------------------------------

/// One session's durable family identity: the ids its family references it
/// by, and its recorded parent edge in every identifier form the roster
/// exposes. Family membership is derived from these edges alone — never
/// from session names — so a parent-reply reaches its true parent across
/// worker restarts and storage moves, and a role-addressed send can never
/// cross families on a name collision.
#[derive(Debug, Clone, Default)]
pub(crate) struct FamilyIdentity {
    /// This session's live active session id.
    pub active_session_id: String,
    /// This session's persisted session id (the durable uuid).
    pub session_id: Option<String>,
    /// This session's session-file path.
    pub session_file: Option<String>,
    /// The parent's live active-session id (subagent sessions).
    pub parent_active_session_id: Option<String>,
    /// The parent's persisted session id (subagent sessions).
    pub parent_session_id: Option<String>,
    /// The parent's session-file path (subagent sessions and seeded rows).
    pub parent_session_path: Option<String>,
    /// This session's RLM depth (roots at 0): the parent rule reads it —
    /// a child sits exactly one level down (TS `selectAgentFamily`).
    pub rlm_depth: u64,
    /// This session's name (the `parent/child` path of its children).
    pub session_name: Option<String>,
}

impl FamilyIdentity {
    /// The identity from the worker's own pushed summary (its wire shape),
    /// with the active session id from the supervisor-link config.
    pub(crate) fn from_summary(summary: Option<&Value>, active_session_id: &str) -> Self {
        let non_empty = |key| summary.and_then(|row| row_str(row, key)).map(str::to_owned);
        FamilyIdentity {
            active_session_id: active_session_id.to_string(),
            session_id: non_empty("sessionId"),
            session_file: non_empty("sessionFile"),
            parent_active_session_id: non_empty("parentActiveSessionId"),
            parent_session_id: non_empty("parentSessionId"),
            parent_session_path: summary.and_then(parent_binding).map(str::to_owned),
            rlm_depth: summary.map_or(0, row_depth),
            session_name: non_empty("sessionName"),
        }
    }

    /// A top-level session has no recorded parent edge in any form.
    fn is_top_level(&self) -> bool {
        self.parent_active_session_id.is_none()
            && self.parent_session_id.is_none()
            && self.parent_session_path.is_none()
    }
}

/// Read in order: supervisor roster, caller identity, durable children.
/// A failed read must not look like a session without family.
struct FamilyRoster {
    sessions: Vec<Value>,
    identity: FamilyIdentity,
    children: Vec<crate::rlm_children::RlmChildIdentity>,
}

impl FamilyRoster {
    async fn read(
        link: &SupervisorLink,
        worker_token: Option<&str>,
        timeout: std::time::Duration,
        own_summary: &std::sync::Mutex<Option<Value>>,
        active_session_id: &str,
        children: Option<&crate::rlm_children::SupervisorChildSessions>,
    ) -> anyhow::Result<Self> {
        let (command, rows) = match worker_token {
            Some(token) => (
                json!({ "type": "list_agent_peers", "workerToken": token, "scope": "roster" }),
                "peers",
            ),
            // Observation and headless sends use the full session walk:
            // live residents and passive ledger children.
            None => (json!({ "type": "list", "all": true }), "sessions"),
        };
        let mut data = link.request_success(command, timeout).await?;
        let sessions = data
            .get_mut(rows)
            .and_then(Value::as_array_mut)
            .map_or_default(std::mem::take);
        let identity = {
            let summary = own_summary
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            FamilyIdentity::from_summary(summary.as_ref(), active_session_id)
        };
        let children = match children {
            Some(children) => children.family_child_identities().await?,
            None => Vec::new(),
        };
        Ok(Self {
            sessions,
            identity,
            children,
        })
    }
}

/// The non-empty string value of one roster-row field.
fn row_str<'a>(row: &'a Value, key: &str) -> Option<&'a str> {
    row.get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
}

/// Registry and parent joins also accept a supervisor row's `id`.
/// Sending prefers the durable `sessionId` before that fallback.
fn row_routing_id(row: &Value) -> Option<&str> {
    family::row_active_id(row).or_else(|| row_str(row, "id"))
}

/// The row's RLM depth (TS `agent.rlmDepth ?? 0`): a row without the
/// field sits at the root depth.
fn row_depth(row: &Value) -> u64 {
    row.get("rlmDepth").and_then(Value::as_u64).unwrap_or(0)
}

/// A summary's session-file parent edge (TS `familyCatalogEntry`:
/// `depth > 0 && parentSessionPath`): a depth-0 binding is a root
/// fork's source, never a parent — the fork stays a root.
fn parent_binding(summary: &Value) -> Option<&str> {
    row_str(summary, "parentSessionPath").filter(|_| row_depth(summary) > 0)
}

/// Whether two session-file paths name the same session: canonical-path
/// equality first, then the durable session id extracted from the file
/// name (the storage-root alias — the same session recorded under the
/// pre-migration root and the migrated root resolves to one parent).
pub(crate) fn same_session_file(left: &str, right: &str) -> bool {
    let canonical = |path: &str| {
        crate::lease::canonical_session_path(Path::new(path))
            .to_string_lossy()
            .to_string()
    };
    if canonical(left) == canonical(right) {
        return true;
    }
    session_file_id(left).is_some_and(|left_id| session_file_id(right) == Some(left_id))
}

/// The durable session id of one session-file path (the `.jsonl` file
/// stem), when the stem parses as a uuid-shaped session id.
fn session_file_id(path: &str) -> Option<String> {
    let stem = Path::new(path).file_stem()?.to_string_lossy().to_string();
    (!stem.is_empty() && uuid::Uuid::parse_str(&stem).is_ok()).then_some(stem)
}

/// Whether `row` is the parent of the session `identity` describes: the
/// persisted session id decides first (it survives worker replacements
/// and storage moves), then the live active id, then the session-file
/// alias (a passivated parent's seeded row carries only the path). A
/// file-bound parent sits exactly one level up when the row records its
/// depth: a same-depth binding is a fork, never a child (TS
/// `selectAgentFamily`).
fn row_is_parent(row: &Value, identity: &FamilyIdentity) -> bool {
    if identity
        .parent_session_id
        .as_deref()
        .is_some_and(|id| row_str(row, "sessionId") == Some(id))
        || identity
            .parent_active_session_id
            .as_deref()
            .is_some_and(|id| row_routing_id(row) == Some(id))
    {
        return true;
    }
    // The peers roster carries the session file under `sessionPath`;
    // the supervisor's own roster rows carry `sessionFile`.
    identity
        .parent_session_path
        .as_deref()
        .is_some_and(|parent_path| {
            row_str(row, "sessionFile")
                .or_else(|| row_str(row, "sessionPath"))
                .is_some_and(|file| same_session_file(file, parent_path))
                && row
                    .get("rlmDepth")
                    .and_then(Value::as_u64)
                    .is_none_or(|depth| depth + 1 == identity.rlm_depth)
        })
}

// The kernel agent_message/agent_observe bridge controllers moved to the
// child modules at the same tree position
// (agent_messaging::{message,observe}); the re-exports keep the facade's
// type paths stable (the agent-family e2e verifier), the binding exposes
// the observe family helper to the tests
// glob. The durable family-edges concern (FamilyIdentity + the row
// classification) stays facade-resident: both controllers drive it.
mod family;
mod message;
mod observe;

pub use message::LinkAgentMessageController;
pub(crate) use observe::LinkAgentObserveController;

impl crate::worker::Worker {
    /// Register the kernel `agent_message.*` and `agent_observe.*` host
    /// handlers of a session this worker opens: the family roster and the
    /// delivery go over the supervisor link, the sender identity is this
    /// worker's published own summary, and the family joins this worker's
    /// RLM child registry (built by `rlm_subagent_host` before the seams
    /// are wired). A worker without a supervisor registers none: there is
    /// nobody to reach.
    pub(crate) fn register_agent_messaging(
        &self,
        handlers: &mut eukhe_core::kernel::HostRequestHandlers,
    ) {
        if self.config.supervisor_socket_path.as_os_str().is_empty() {
            return;
        }
        let link = Arc::new(SupervisorLink::new(
            self.config.supervisor_socket_path.clone(),
        ));
        let children = self.rlm_children.get().cloned();
        let sender = Arc::new(LinkAgentMessageController::new(
            Arc::clone(&link),
            self.config.active_session_id.clone(),
            self.config.token.clone(),
            Arc::clone(&self.own_summary),
            children.clone(),
        ));
        let observer = Arc::new(LinkAgentObserveController::new(
            link,
            self.config.active_session_id.clone(),
            Some(self.config.token.clone()),
            Arc::clone(&self.own_summary),
            children,
        ));
        eukhe_core::agent_messaging::register_agent_message_host_handlers(sender, handlers);
        eukhe_core::agent_messaging::register_agent_observe_host_handlers(observer, handlers);
    }
}

// The controller test battery moved to the child module at the same tree
// position (agent_messaging::controller_tests); the #[cfg(test)] decl
// rides at the facade tail.
#[cfg(test)]
mod controller_tests;
