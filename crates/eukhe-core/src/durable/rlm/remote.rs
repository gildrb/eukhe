//! `@remote`: a Python function of the kernel that the
//! host offers as a dynamic tool.
//!
//! The runtime's `@remote` decorator announces the function with the
//! `remote.register` host request: its tool name, the module and qualified
//! name the kernel calls it by, its docstring and the JSON schema of its
//! keyword arguments. The session joins it to the tool surface as
//! `remote/<name>`, reached only through `dyn` (S7: a dynamic tool never
//! enters the roster). A call resolves the calling conversation's kernel
//! and sends it a `call` request ([`ReplKernelManager::remote_call`]),
//! bounded by the session's blocking budget (S2); the `dyn` call's result
//! keeps S2's output limits. A function that fails, hangs or is not in that
//! kernel answers a typed error, and the kernel keeps serving.
//!
//! [`ReplKernelManager::remote_call`]: crate::kernel::ReplKernelManager::remote_call

use std::sync::{Arc, Weak};

use eukhe_durable::harness::types::{ToolExecutionResult, ToolRegistration};
use eukhe_types::pi_ai::{TextContent, ToolSchema, UserContentBlock};
use serde::Deserialize;
use serde_json::{json, Value};

use super::super::HostDeps;
use super::host::serve;
use super::RlmRuntime;
use crate::durable::tool_surface::kernel_manager;

/// The name prefix of a `@remote` function's dynamic tool.
pub(crate) const REMOTE_PREFIX: &str = "remote/";

/// The identity of a `@remote` tool's result details.
const REMOTE_VERSION: &str = "remote@1";

/// One `remote.register` request: the runtime's announcement of a
/// function.
#[derive(Debug, Clone, Deserialize)]
struct Announcement {
    name: String,
    module: String,
    function: String,
    description: String,
    parameters: Value,
}

/// Register `remote.register`: each announced function joins the tool
/// surface (replacing a same-named one).
pub(super) fn register(runtime: &Arc<RlmRuntime>) {
    runtime.deps.host_requests.register(
        "remote.register",
        serve(&runtime.deps, |deps, call| async move {
            let announcement: Announcement = serde_json::from_value(call.data)
                .map_err(|error| anyhow::anyhow!("remote.register: {error}"))?;
            anyhow::ensure!(
                announcement.parameters.get("type").and_then(Value::as_str) == Some("object"),
                "remote.register: parameters must be an object schema"
            );
            let tool = remote_tool(Arc::downgrade(&deps), announcement);
            let name = tool.name.clone();
            deps.tool_surface.join(Arc::new(tool));
            Ok(json!({ "tool": name }))
        }),
    );
}

/// The dynamic tool of one announced function.
fn remote_tool(deps: Weak<HostDeps>, announcement: Announcement) -> ToolRegistration {
    let Announcement {
        name,
        module,
        function,
        description,
        parameters,
    } = announcement;
    let tool_name = format!("{REMOTE_PREFIX}{name}");
    let description = if description.trim().is_empty() {
        format!("The kernel's Python function {module}.{function} (@remote).")
    } else {
        format!("{description} (the kernel's Python function {module}.{function}, @remote)")
    };
    let called = tool_name.clone();
    ToolRegistration::new(
        tool_name,
        description,
        ToolSchema::from(parameters),
        move |args: Value, api, cx| {
            let deps = Weak::clone(&deps);
            let module = module.clone();
            let function = function.clone();
            let called = called.clone();
            async move {
                let details = json!({ "version": REMOTE_VERSION, "name": called });
                let response: anyhow::Result<Value> = async {
                    let deps = deps
                        .upgrade()
                        .ok_or_else(|| anyhow::anyhow!("the session is closed"))?;
                    let budget_ms =
                        u64::try_from(deps.blocking_budget().as_millis()).unwrap_or(u64::MAX);
                    let manager = kernel_manager(&deps, &*api, &cx).await?;
                    Ok(manager
                        .remote_call(&module, &function, &args, budget_ms)
                        .await?)
                }
                .await;
                let (text, is_error) = match response {
                    Ok(Value::String(text)) => (text, None),
                    Ok(value) => (value.to_string(), None),
                    Err(error) => (format!("{called} failed: {error}"), Some(true)),
                };
                Ok(ToolExecutionResult {
                    output: Some(vec![UserContentBlock::Text(TextContent::new(text))]),
                    is_error,
                    details: Some(details.into()),
                    ..ToolExecutionResult::default()
                })
            }
        },
    )
}
