use std::future::Future;
use std::sync::{Arc, Weak};

use futures::FutureExt;
use serde_json::{json, Value};

use super::{background, RlmRuntime};
use crate::execution::kernel::shared::{HostRequestHandlers, HostRequestPayload};
use crate::orchestration::cron::rlm_heartbeat::{
  handle_rlm_heartbeat_host_request, SessionBinding,
};
use crate::orchestration::cron::store::AgentCronJobStore;
use crate::session::{HostCall, HostCallHandler, HostDeps};

pub(super) const SESSION_ENDED: &str = "the session ended before the request could be served";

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
      let Some(owner) = weak.upgrade() else {
        return Err(::core::convert::Into::into(anyhow::anyhow!(ended)));
      };
      answer(owner, call).await
    }
    .boxed()
  })
}

pub(crate) fn optional<'a, T, E>(
  value: Option<&'a Value>,
  parse: impl FnOnce(&'a Value) -> Option<T>,
  error: impl FnOnce() -> E,
) -> Result<Option<T>, E> {
  match value {
    None | Some(Value::Null) => Ok(None),
    Some(value) => parse(value).map(Some).ok_or_else(error),
  }
}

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
  crate::providers::mcp::McpManager::register_host_handlers(&deps.mcp, &mut mcp);
  register_payload_handlers(deps, &mcp);
  register_model_info(runtime);
}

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

fn register_heartbeats(deps: &HostDeps) {
  let (store, mutation_hook) = if let Some(wiring) = &deps.cron {
    (Arc::clone(&wiring.store), wiring.mutation_hook.clone())
  } else {
    (
      Arc::new(AgentCronJobStore::new(
        deps.agent_dir.join("cron-jobs.json"),
      )),
      None,
    )
  };
  let (active_session_id, binding) = if let Some(binding) = deps
    .cron
    .as_ref()
    .and_then(|wiring| wiring.binding.as_ref())
  {
    (
      binding.active_session_id.clone(),
      SessionBinding {
        session_id: binding.session_id.clone(),
        session_file: binding.session_file.clone(),
        cwd: binding.cwd.clone(),
      },
    )
  } else {
    (deps.session_id.clone(), fallback_binding(deps))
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
