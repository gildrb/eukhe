//! The RLM host requests that do not touch the turn boundary: the
//! session-internal heartbeats (`rlm_heartbeat.*`), the kernel's generic MCP
//! bridge (`mcp.*`), and `model.info`.

use std::future::Future;
use std::sync::{Arc, Weak};

use futures::FutureExt;
use serde_json::{json, Value};

use super::super::{HostCall, HostCallHandler, HostDeps};
use super::{background, RlmRuntime};
use crate::cron::rlm_heartbeat::{handle_rlm_heartbeat_host_request, SessionBinding};
use crate::cron::store::AgentCronJobStore;
use crate::kernel::shared::{HostRequestHandlers, HostRequestPayload};

pub(super) const SESSION_ENDED: &str = "the session ended before the request could be served";

/// A session request keeps its owner alive only while being served. Upgrade
/// on the first poll, not when the registry hands out the future.
pub(super) fn serve<T, F>(
    owner: &Arc<T>,
    answer: impl Fn(Arc<T>, HostCall) -> F + Copy + Send + Sync + 'static,
) -> HostCallHandler
where
    T: Send + Sync + 'static,
    F: Future<Output = anyhow::Result<Value>> + Send + 'static,
{
    serve_with_error(owner, SESSION_ENDED, answer)
}

pub(super) fn serve_with_error<T, F>(
    owner: &Arc<T>,
    ended: &'static str,
    answer: impl Fn(Arc<T>, HostCall) -> F + Copy + Send + Sync + 'static,
) -> HostCallHandler
where
    T: Send + Sync + 'static,
    F: Future<Output = anyhow::Result<Value>> + Send + 'static,
{
    let weak = Arc::downgrade(owner);
    Arc::new(move |call| {
        let weak = Weak::clone(&weak);
        async move {
            let owner = weak.upgrade().ok_or_else(|| anyhow::anyhow!(ended))?;
            answer(owner, call).await
        }
        .boxed()
    })
}

/// Optional kernel fields treat null as omitted, but reject other malformed values.
pub(in crate::durable) fn optional<'a, T, E>(
    value: Option<&'a Value>,
    parse: impl FnOnce(&'a Value) -> Option<T>,
    error: impl FnOnce() -> E,
) -> Result<Option<T>, E> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => parse(value).map(Some).ok_or_else(error),
    }
}

/// The heartbeat request types.
const RLM_HEARTBEAT_REQUESTS: [&str; 4] = [
    "rlm_heartbeat.list",
    "rlm_heartbeat.create",
    "rlm_heartbeat.update",
    "rlm_heartbeat.delete",
];

pub(super) fn register(runtime: &Arc<RlmRuntime>) {
    let deps = &runtime.deps;
    register_heartbeats(deps);
    let mut mcp = HostRequestHandlers::new();
    crate::mcp::McpManager::register_host_handlers(&deps.mcp, &mut mcp);
    register_payload_handlers(deps, &mcp);
    register_model_info(runtime);
}

/// Adapt handlers written against the kernel's payload shape into the
/// session registry (they take no call context).
fn register_payload_handlers(deps: &HostDeps, handlers: &HostRequestHandlers) {
    for (request_type, handler) in handlers.iter() {
        let handler = Arc::clone(handler);
        let adapted: HostCallHandler = Arc::new(move |call: HostCall| {
            handler(HostRequestPayload {
                data: call.data,
                cell_source_code: None,
            })
        });
        deps.host_requests.register(request_type, adapted);
    }
}

/// `rlm_heartbeat.*`: the embedding's scheduled-jobs store and session
/// identity when wired (the daemon worker), else the private
/// `<agent_dir>/cron-jobs.json` store bound to this session.
fn register_heartbeats(deps: &HostDeps) {
    let (store, mutation_hook) = match &deps.cron {
        Some(wiring) => (Arc::clone(&wiring.store), wiring.mutation_hook.clone()),
        None => (
            Arc::new(AgentCronJobStore::new(
                deps.agent_dir.join("cron-jobs.json"),
            )),
            None,
        ),
    };
    let (active_session_id, binding) = match deps
        .cron
        .as_ref()
        .and_then(|wiring| wiring.binding.as_ref())
    {
        Some(binding) => (
            binding.active_session_id.clone(),
            SessionBinding {
                session_id: binding.session_id.clone(),
                session_file: binding.session_file.clone(),
                cwd: binding.cwd.clone(),
            },
        ),
        None => (deps.session_id.clone(), fallback_binding(deps)),
    };
    let binding = Arc::new(binding);
    for request_type in RLM_HEARTBEAT_REQUESTS {
        let store = Arc::clone(&store);
        let active_session_id = active_session_id.clone();
        let binding = Arc::clone(&binding);
        let mutation_hook = mutation_hook.clone();
        let handler: HostCallHandler = Arc::new(move |call: HostCall| {
            let store = Arc::clone(&store);
            let active_session_id = active_session_id.clone();
            let binding = Arc::clone(&binding);
            let mutation_hook = mutation_hook.clone();
            async move {
                let outcome = handle_rlm_heartbeat_host_request(
                    request_type,
                    &call.data,
                    &store,
                    &active_session_id,
                    &binding,
                )?;
                // The embedding withdraws the queued fire and re-arms its
                // scheduler (TS daemon-mode's heartbeat controllers).
                if let (Some(mutation), Some(hook)) = (outcome.mutation, &mutation_hook) {
                    hook(mutation).await;
                }
                Ok(outcome.response)
            }
            .boxed()
        });
        deps.host_requests.register(request_type, handler);
    }
}

/// The session identity kernel-created heartbeats bind to without an
/// embedding binding: the durable session id, its storage directory (the
/// durable session has no single file), and its cwd.
fn fallback_binding(deps: &HostDeps) -> SessionBinding {
    SessionBinding {
        session_id: deps.session_id.clone(),
        session_file: deps
            .storage_dir
            .as_ref()
            .map_or_default(|dir| dir.display().to_string()),
        cwd: deps.cwd.display().to_string(),
    }
}

/// `model.info`: the model the requesting conversation runs now (`id`,
/// `provider`, input modalities, and its catalog `inputLimits`, `null`
/// when it has none); nulls and no inputs when it has none.
fn register_model_info(runtime: &Arc<RlmRuntime>) {
    let handler = serve(runtime, |runtime, call| async move {
        let (_, agent) = runtime.target(call.call.as_ref(), &background()).await?;
        Ok(model_info(&runtime, agent.model.as_ref()))
    });
    runtime.deps.host_requests.register("model.info", handler);
}

fn model_info(
    runtime: &RlmRuntime,
    model: Option<&eukhe_durable::harness::types::ModelRef>,
) -> Value {
    let catalog = model.and_then(|model| runtime.model(model));
    let input: Vec<&'static str> = catalog.as_ref().map_or_default(|catalog| {
        catalog
            .input
            .iter()
            .map(|modality| modality.as_str())
            .collect()
    });
    json!({
        "id": model.map(|model| &model.model_id),
        "provider": model.map(|model| &model.provider),
        "input": input,
        "inputLimits": catalog.and_then(|catalog| catalog.input_limits),
    })
}
