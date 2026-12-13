//! `eukhe.documents`: the session's documents (`eukhe_docs::Documents`,
//! one edit store per session) behind the wire `read`, `write`, `edit`,
//! `grep`, and `glob` tools and the kernel's `fs.*` host requests. Both entry points
//! decode through one contract per function and share the store, so a
//! `read()` in the kernel makes its lines anchorable for the `edit` tool and
//! the other way round. `read` also serves the internal URLs (`urls`), and
//! `ssh://` through the user's own `ssh` program (`ssh`). A durable
//! session keeps its seen lines in its storage (`seen_log`), so the next
//! process of the session anchors edits to the lines the model saw.

mod contract;
mod probe;
mod requests;
mod seen_log;
#[cfg(test)]
mod seen_tests;
mod ssh;
mod tool;
mod urls;

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Weak};

use eukhe_chord::context::Context;
use eukhe_docs::Documents;
use eukhe_durable::harness::define::define_extension;
use eukhe_durable::harness::types::{Extension, ToolExecutionApi};

use self::contract::Function;
pub(super) use self::contract::{EDIT_ALIASES, PATH_ALIASES, WRITE_ALIASES};
use super::claims::Claims;
use super::path_policy::{call_policy, session_policy, DocumentsGate, EditorAsk};
use super::settings::EukheSettings;
use super::HostDeps;
use crate::memory::Memory;
use crate::resources::LoadedResources;

/// The extension's name.
pub const DOCUMENTS_EXTENSION: &str = "eukhe.documents";

/// The wire `edit` tool's name.
pub const EDIT_TOOL_NAME: &str = Function::Edit.name();

/// What the requests and the tools share.
pub(crate) struct DocumentsHost {
    documents: Documents,
    claims: Arc<Claims>,
    /// The root of `repo://`: the session's working directory.
    workspace: PathBuf,
    /// The skills `skill://` serves.
    resources: Arc<LoadedResources>,
    /// The chat memory `memory://` serves; `None` without one.
    memory: Option<Memory>,
    /// The session (its MCP servers and kernels) `mcp://` reads through;
    /// weak: the session's host requests own this host.
    deps: Weak<HostDeps>,
    /// The gate's inputs once the session closed: the agent dir and
    /// settings the path policy derives its protected and own sets from.
    gate: GateInputs,
}

/// What the gate of a call reads once the session closed.
pub(crate) struct GateInputs {
    pub(crate) agent_dir: PathBuf,
    pub(crate) settings: Arc<EukheSettings>,
}

impl DocumentsHost {
    /// The gate of one call of `api`'s conversation (a kernel request
    /// without one: none) working in `workspace`: the session's path
    /// policy, whose own set refuses a write, and the session's editor
    /// sink, asked about each irreversible access; each question's id
    /// starts with the id of `api`'s tool call (a kernel request: a fresh
    /// id).
    async fn gate(
        &self,
        workspace: &Path,
        api: Option<&dyn ToolExecutionApi>,
        cx: &Context,
    ) -> DocumentsGate {
        let conversation = api.map(ToolExecutionApi::conversation_id);
        let deps = self.deps.upgrade();
        let policy = match &deps {
            Some(deps) => call_policy(deps, conversation, workspace, cx).await,
            None => session_policy(&self.gate.agent_dir, &self.gate.settings, workspace, &[]),
        };
        let editor = deps
            .and_then(|deps| deps.editor_permission.clone())
            .map(|sink| {
                let call = api.map(|api| api.call_id().to_owned());
                EditorAsk {
                    sink,
                    prefix: call
                        .clone()
                        .unwrap_or_else(|| format!("fs-{}", uuid::Uuid::new_v4().simple())),
                    call,
                    asked: AtomicU64::new(0),
                    runtime: tokio::runtime::Handle::current(),
                }
            });
        DocumentsGate { policy, editor }
    }
}

/// The documents extension of one session. Path locks live under
/// `<agent dir>/locks`, shared by every session of the eukhe home.
#[must_use]
pub fn extension(deps: &Arc<HostDeps>) -> Arc<Extension> {
    let lock_dir = deps.agent_dir.join("locks");
    let home = eukhe_types::platform::home_dir();
    let documents = match &deps.storage_dir {
        Some(dir) => {
            Documents::journaled(lock_dir, home, Arc::new(seen_log::SeenLog::in_storage(dir)))
        }
        None => Documents::new(lock_dir, home),
    };
    let host = Arc::new(DocumentsHost {
        documents,
        claims: Arc::clone(&deps.claims),
        workspace: deps.cwd.clone(),
        resources: Arc::clone(&deps.resources),
        memory: deps.memory.clone(),
        deps: Arc::downgrade(deps),
        gate: GateInputs {
            agent_dir: deps.agent_dir.clone(),
            settings: Arc::clone(&deps.settings),
        },
    });
    requests::register(&deps.host_requests, &host);
    define_extension(Extension {
        tools: [
            Function::Read,
            Function::Write,
            Function::Edit,
            Function::Grep,
            Function::Glob,
        ]
        .into_iter()
        .map(|function| tool::document_tool(function, &host, deps))
        .collect(),
        ..Extension::named(DOCUMENTS_EXTENSION)
    })
}
