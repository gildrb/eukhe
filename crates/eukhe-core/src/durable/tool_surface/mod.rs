//! The tool surface: the session's roster of tools is
//! fixed when it opens ([`eukhe_durable::harness::registry::Registry::fix_roster`]);
//! a tool that comes later (an MCP server's tool, a host tool that joins)
//! is reached through the one roster tool `dyn`, which lists the dynamic
//! tools and calls one by name with arguments. `report_issue`, the `AutoQA`
//! path, is one of them: an agent reports a tool that failed or did not do
//! what its description says, and the report is stored in the session as a
//! display-only row the user sees.

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use eukhe_ai::typebox::{Options, TSchema, Type};
use eukhe_ai::utils::validation::validate_tool_arguments;
use eukhe_bend::rules::tool_surface;
use eukhe_chord::context::Context;
use eukhe_durable::harness::define::define_tool;
use eukhe_durable::harness::types::{
    Extension, SubmissionDraft, ToolExecutionApi, ToolExecutionResult, ToolRegistration,
    WriteSubmissionDraft,
};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_types::pi_ai::{IndexMap, TextContent, ToolCall, UserContent, UserContentBlock};
use serde_json::{json, Value};

use super::entries::custom_entry_draft;
use super::tool_contract;
use super::HostDeps;
use crate::kernel::ReplKernelManager;

/// The extension name.
pub const DYN_EXTENSION: &str = "eukhe.dyn";

/// The roster tool that reaches the dynamic tools.
pub const DYN_TOOL_NAME: &str = "dyn";

/// The durable identity of `dyn`'s contract.
const DYN_VERSION: &str = "dyn@1";

/// The dynamic tool an agent reports a tool problem with.
pub const REPORT_ISSUE: &str = "report_issue";

/// The custom type of a reported tool issue's row (display-only).
pub const TOOL_ISSUE_CUSTOM_TYPE: &str = "eukhe.tool_issue";

/// The name prefix of an MCP server's tool: `mcp/<server>/<tool>`.
const MCP_PREFIX: &str = "mcp/";

/// How long one server may take to list or run a tool.
const MCP_TIMEOUT_MS: u64 = 30_000;

const DYN_DESCRIPTION: &str = "Call tools not in your tool list: MCP tools \
(`mcp/<server>/<tool>`), tools that joined after the session started, and \
`report_issue`. No `name`: list them with descriptions; `name` + `arguments`: \
run one. When a tool fails or misbehaves, call `report_issue` with `tool` and \
`description`; the user sees it.";

const REPORT_ISSUE_DESCRIPTION: &str = "Report a problem with a tool: it failed, \
or it did not do what its description says. Arguments: `tool` (the tool's name), \
`description` (what went wrong). The user sees the report.";

/// The session's dynamic tools: the host tools that joined after the roster
/// was fixed, reached only through `dyn`; none ever joins the roster. Which
/// tools `dyn` reaches is the compiled core's decision (bend/tools.bend
/// `step`, `dyn_call`); this keeps the registrations, in first-join order.
#[derive(Clone, Default)]
pub struct ToolSurface {
    inner: Arc<Mutex<Surface>>,
}

/// The registrations and the dynamic tools as the model keeps them.
#[derive(Default)]
struct Surface {
    /// Each name's number on the model's side.
    ids: HashMap<String, u64>,
    /// The latest registration of each joined tool, by number.
    tools: IndexMap<u64, Arc<ToolRegistration>>,
    /// The model's dynamic tools (`Sess.dyn`).
    dynamic: Vec<u64>,
}

impl Surface {
    /// The number of the tool named `name`.
    fn id(&mut self, name: &str) -> u64 {
        let next = self.ids.len() as u64;
        *self.ids.entry(name.to_owned()).or_insert(next)
    }
}

impl ToolSurface {
    fn surface(&self) -> std::sync::MutexGuard<'_, Surface> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `tool` joins: `dyn` reaches it; a joined tool with its name is
    /// replaced.
    pub fn join(&self, tool: Arc<ToolRegistration>) {
        let mut surface = self.surface();
        let id = surface.id(&tool.name);
        surface.dynamic = tool_surface::join(&surface.dynamic, id);
        surface.tools.insert(id, tool);
    }

    /// The tool named `name` quits: `dyn` no longer reaches it.
    pub fn quit(&self, name: &str) {
        let mut surface = self.surface();
        let id = surface.id(name);
        surface.dynamic = tool_surface::quit(&surface.dynamic, id);
        if !tool_surface::reaches(&surface.dynamic, id) {
            surface.tools.shift_remove(&id);
        }
    }

    /// The joined tool named `name`, when `dyn` reaches it.
    #[must_use]
    pub fn tool(&self, name: &str) -> Option<Arc<ToolRegistration>> {
        let surface = self.surface();
        let id = *surface.ids.get(name)?;
        if tool_surface::reaches(&surface.dynamic, id) {
            surface.tools.get(&id).cloned()
        } else {
            None
        }
    }

    /// The tools `dyn` reaches, in first-join order.
    #[must_use]
    pub fn joined(&self) -> Vec<Arc<ToolRegistration>> {
        let surface = self.surface();
        surface
            .tools
            .iter()
            .filter(|(&id, _)| tool_surface::reaches(&surface.dynamic, id))
            .map(|(_, tool)| Arc::clone(tool))
            .collect()
    }
}

/// How a `dyn` call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Done,
    Failed,
}

/// A text result of `dyn` with `details`.
fn text_result(text: String, details: Value, outcome: Outcome) -> ToolExecutionResult {
    ToolExecutionResult {
        output: Some(vec![UserContentBlock::Text(TextContent::new(text))]),
        is_error: match outcome {
            Outcome::Done => None,
            Outcome::Failed => Some(true),
        },
        details: Some(details.into()),
        ..ToolExecutionResult::default()
    }
}

/// Why the calling conversation's kernel manager is unavailable
/// ([`kernel_manager`]).
#[derive(Debug, thiserror::Error)]
pub(crate) enum KernelAccessError {
    /// The session's kernel pool is gone.
    #[error("the session has no kernel")]
    NoKernel,
    /// The calling conversation's agent did not resolve.
    #[error(transparent)]
    Agent(SessionError),
    /// The pool has no kernel for the conversation (the session closed,
    /// or its snapshot directory cannot be created).
    #[error("{0:#}")]
    Kernel(#[source] anyhow::Error),
    /// The kernel did not boot.
    #[error("{0:#}")]
    Boot(#[source] anyhow::Error),
}

/// The booted kernel manager of the calling conversation (booting it): the
/// session's MCP client runs in the kernel.
#[tracing::instrument(name = "dyn.kernel", skip_all)]
pub(crate) async fn kernel_manager(
    deps: &HostDeps,
    api: &dyn ToolExecutionApi,
    cx: &Context,
) -> Result<ReplKernelManager, KernelAccessError> {
    let pool = deps
        .rlm_kernels
        .get()
        .and_then(Weak::upgrade)
        .ok_or(KernelAccessError::NoKernel)?;
    let cwd = api
        .agent(cx)
        .await
        .map_err(KernelAccessError::Agent)?
        .cwd
        .clone()
        .map_or_else(|| deps.cwd.clone(), PathBuf::from);
    let kernel = pool
        .kernel(api.conversation_id(), cwd)
        .map_err(KernelAccessError::Kernel)?;
    kernel
        .provisioner
        .ensure(None, None)
        .await
        .map_err(KernelAccessError::Boot)
}

/// One `dyn` call: list the dynamic tools, or run the one named.
#[tracing::instrument(name = "dyn.call", skip_all)]
async fn call(
    deps: Arc<HostDeps>,
    params: Value,
    api: Arc<dyn ToolExecutionApi>,
    cx: Context,
) -> SessionResult<ToolExecutionResult> {
    let name = params.get("name").and_then(Value::as_str);
    let arguments = params
        .get("arguments")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let Some(name) = name else {
        let mut lines = vec![format!("{REPORT_ISSUE}: {REPORT_ISSUE_DESCRIPTION}")];
        let mut names = vec![REPORT_ISSUE.to_owned()];
        for tool in deps.tool_surface.joined() {
            lines.push(format!(
                "{}: {} Arguments: {}",
                tool.name,
                tool.description,
                tool.parameters.json()
            ));
            names.push(tool.name.clone());
        }
        if !deps.generic_mcp_servers.is_empty() {
            match kernel_manager(&deps, &*api, &cx).await {
                Ok(manager) => {
                    let listing = manager
                        .mcp_tool_listing(&deps.generic_mcp_servers, MCP_TIMEOUT_MS)
                        .await
                        .unwrap_or_default();
                    for connection in listing {
                        let server = connection["server"].as_str().unwrap_or_default();
                        if let Some(error) = connection["error"].as_str() {
                            lines.push(format!("MCP server {server} is unavailable: {error}"));
                        }
                        for tool in connection["tools"].as_array().into_iter().flatten() {
                            let name = format!(
                                "{MCP_PREFIX}{server}/{}",
                                tool["name"].as_str().unwrap_or_default()
                            );
                            lines.push(format!(
                                "{name}: {}",
                                tool["description"].as_str().unwrap_or_default()
                            ));
                            names.push(name);
                        }
                    }
                }
                Err(error) => lines.push(format!("The MCP servers are unavailable: {error}")),
            }
        }
        return Ok(text_result(
            lines.join("\n"),
            json!({ "version": DYN_VERSION, "tools": names }),
            Outcome::Done,
        ));
    };
    let details = json!({ "version": DYN_VERSION, "name": name });
    if name == REPORT_ISSUE {
        let field = |key: &str| {
            arguments
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
        };
        let (Some(tool), Some(description)) = (field("tool"), field("description")) else {
            return Ok(text_result(
                format!("{REPORT_ISSUE} needs the arguments `tool` and `description`, both text."),
                details,
                Outcome::Failed,
            ));
        };
        let entry = custom_entry_draft(
            TOOL_ISSUE_CUSTOM_TYPE,
            UserContent::Text(format!("Tool issue reported for {tool}: {description}")),
            true,
            Some(json!({ "tool": tool, "description": description })),
            crate::autonomous::now_millis(),
        )?;
        let harness = deps
            .harness
            .get()
            .ok_or_else(|| SessionError::error("the session is not open"))?;
        let Some(conversation) = harness.conversation(api.conversation_id(), &cx).await? else {
            return Err(SessionError::error(
                "the calling conversation does not exist",
            ));
        };
        conversation
            .submit(
                SubmissionDraft::Write(WriteSubmissionDraft {
                    request_id: None,
                    entry,
                }),
                &cx,
            )
            .await?;
        return Ok(text_result(
            format!("Recorded the issue with {tool}; the user sees it in the session."),
            details,
            Outcome::Done,
        ));
    }
    if let Some(path) = name.strip_prefix(MCP_PREFIX) {
        let Some((server, tool)) = path
            .split_once('/')
            .filter(|(server, _)| deps.generic_mcp_servers.iter().any(|known| known == server))
        else {
            return Ok(text_result(
                format!("No MCP server of this session has the tool {name}; call {DYN_TOOL_NAME} without a name to list them."),
                details,
                Outcome::Failed,
            ));
        };
        let failed = |error: &dyn std::fmt::Display, details| {
            text_result(format!("{name} failed: {error}"), details, Outcome::Failed)
        };
        // An MCP tool's effect is unknown, so irreversible: the editor
        // attached through ACP has its say first (spec I12).
        let allowed = super::editor_permission::allows(
            deps.editor_permission.clone(),
            format!("{}:mcp", api.call_id()),
            Some(api.call_id().to_owned()),
            name.to_owned(),
            vec![eukhe_types::effects::EffectClass::Unknown],
        )
        .await;
        if !allowed {
            return Ok(text_result(
                format!(
                    "{name} did not run: {}.",
                    super::editor_permission::EDITOR_REFUSED
                ),
                details,
                Outcome::Failed,
            ));
        }
        return Ok(match kernel_manager(&deps, &*api, &cx).await {
            Err(error) => failed(&error, details),
            Ok(manager) => match manager
                .mcp_tool_call(server, tool, &Value::Object(arguments), MCP_TIMEOUT_MS)
                .await
            {
                Ok(Value::String(text)) => text_result(text, details, Outcome::Done),
                Ok(value) => text_result(value.to_string(), details, Outcome::Done),
                Err(error) => failed(&error, details),
            },
        });
    }
    let Some(tool) = deps.tool_surface.tool(name) else {
        return Ok(text_result(
            format!("No dynamic tool is named {name}; call {DYN_TOOL_NAME} without a name to list them."),
            details,
            Outcome::Failed,
        ));
    };
    let declared = tool.tool();
    let arguments = match &tool.prepare_arguments {
        Some(prepare) => prepare(Value::Object(arguments))?,
        None => Value::Object(arguments),
    };
    let checked = validate_tool_arguments(
        &declared,
        &ToolCall {
            name: declared.name.clone(),
            arguments: arguments.as_object().cloned().unwrap_or_default(),
            ..ToolCall::default()
        },
    );
    match checked {
        Ok(arguments) => (tool.execute)(arguments, api, cx).await,
        Err(error) => Ok(text_result(
            format!("Invalid arguments for {name}: {error}"),
            details,
            Outcome::Failed,
        )),
    }
}

/// The `eukhe.dyn` extension: the `dyn` tool.
pub(crate) fn extension(deps: &Arc<HostDeps>) -> Arc<Extension> {
    let deps = Arc::downgrade(deps);
    let tool = ToolRegistration::new(
        DYN_TOOL_NAME,
        DYN_DESCRIPTION,
        tool_contract::parameters(
            1,
            [
                ("name", Type::optional(Type::string())),
                (
                    "arguments",
                    Type::optional(Type::object_with(
                        std::iter::empty::<(&str, TSchema)>(),
                        Options::new().set("additionalProperties", true),
                    )),
                ),
            ],
        ),
        move |params, api, cx| {
            let deps = deps.upgrade();
            async move {
                let deps = deps.ok_or_else(|| SessionError::error("the session is closed"))?;
                call(deps, params, api, cx).await
            }
        },
    );
    Arc::new(Extension {
        tools: vec![define_tool(tool)],
        ..Extension::named(DYN_EXTENSION)
    })
}
