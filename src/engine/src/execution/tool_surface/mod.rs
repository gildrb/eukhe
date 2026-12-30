#[cfg(test)]
mod tests;

use std::collections::HashMap;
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
use eukhe_types::pi_ai::{IndexMap, ToolCall, UserContent};
use serde_json::{json, Value};

use crate::execution::kernel::ReplKernelManager;
use crate::execution::tool_contract::{self, failure, result};
use crate::session::HostDeps;
use crate::storage::entries::custom_entry_draft;

pub const DYN_EXTENSION: &str = "eukhe.dyn";

pub const DYN_TOOL_NAME: &str = "dyn";

const DYN_VERSION: &str = "dyn@1";

pub const REPORT_ISSUE: &str = "report_issue";

pub const TOOL_ISSUE_CUSTOM_TYPE: &str = "eukhe.tool_issue";

const MCP_PREFIX: &str = "mcp/";

const MCP_TIMEOUT_MS: u64 = 30_000;

const DYN_DESCRIPTION: &str = "Call tools not in your tool list: MCP tools \
(`mcp/<server>/<tool>`), tools that joined after the session started, and \
`report_issue`. No `name`: list them with descriptions; `name` + `arguments`: \
run one. When a tool fails or misbehaves, call `report_issue` with `tool` and \
`description`; the user sees it.";

const REPORT_ISSUE_DESCRIPTION: &str = "Report a problem with a tool: it failed, \
or it did not do what its description says. Arguments: `tool` (the tool's name), \
`description` (what went wrong). The user sees the report.";

#[derive(Clone, Default)]
pub struct ToolSurface {
  inner: Arc<Mutex<Surface>>,
}

#[derive(Default)]
struct Surface {
  ids: HashMap<String, u64>,
  tools: IndexMap<u64, Arc<ToolRegistration>>,
  dynamic: Vec<u64>,
}

impl Surface {
  fn id(&mut self, name: &str) -> u64 {
    let next = self.ids.len() as u64;
    *self.ids.entry(name.to_owned()).or_insert(next)
  }
}

impl ToolSurface {
  fn surface(&self) -> std::sync::MutexGuard<'_, Surface> {
    self.inner.lock().unwrap_or_else(PoisonError::into_inner)
  }

  pub fn join(&self, tool: Arc<ToolRegistration>) {
    let mut surface = self.surface();
    let id = surface.id(&tool.name);
    surface.dynamic = tool_surface::join(&surface.dynamic, id);
    surface.tools.insert(id, tool);
  }

  pub fn quit(&self, name: &str) {
    let mut surface = self.surface();
    let id = surface.id(name);
    surface.dynamic = tool_surface::quit(&surface.dynamic, id);
    if !tool_surface::reaches(&surface.dynamic, id) {
      surface.tools.shift_remove(&id);
    }
  }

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

#[derive(Debug, thiserror::Error)]
pub(crate) enum KernelAccessError {
  #[error("the session has no kernel")]
  NoKernel,
  #[error(transparent)]
  Agent(SessionError),
  #[error("{0:#}")]
  Kernel(#[source] anyhow::Error),
  #[error("{0:#}")]
  Boot(#[source] anyhow::Error),
}

#[tracing::instrument(name = "dyn.kernel", skip_all)]
pub(crate) async fn kernel_manager(
  deps: &HostDeps,
  api: &dyn ToolExecutionApi,
  cx: &Context,
) -> Result<ReplKernelManager, KernelAccessError> {
  let Some(pool) = deps.rlm_kernels.get().and_then(Weak::upgrade) else {
    return Err(::core::convert::Into::into(KernelAccessError::NoKernel));
  };
  let cwd = deps.tool_cwd(
    api
      .agent(cx)
      .await
      .map_err(KernelAccessError::Agent)?
      .as_ref(),
  );
  let kernel = pool
    .kernel(api.conversation_id(), cwd)
    .map_err(KernelAccessError::Kernel)?;
  kernel
    .provisioner
    .ensure(None, None)
    .await
    .map_err(KernelAccessError::Boot)
}

#[tracing::instrument(name = "dyn.call", skip_all)]
async fn call(
  deps: Arc<HostDeps>,
  mut params: Value,
  api: Arc<dyn ToolExecutionApi>,
  cx: Context,
) -> SessionResult<ToolExecutionResult> {
  let take_arguments = |value: &mut Value| value.as_object_mut().map_or_default(std::mem::take);
  let mut arguments = params.get_mut("arguments").map_or_default(take_arguments);
  let Some(name) = params.get("name").and_then(Value::as_str) else {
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
    return Ok(result(
      lines.join("\n"),
      [],
      json!({ "version": DYN_VERSION, "tools": names }),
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
      return Ok(failure(
        format!("{REPORT_ISSUE} needs the arguments `tool` and `description`, both text."),
        details,
      ));
    };
    let entry = custom_entry_draft(
      TOOL_ISSUE_CUSTOM_TYPE,
      UserContent::Text(format!("Tool issue reported for {tool}: {description}")),
      true,
      Some(json!({ "tool": tool, "description": description })),
      crate::execution::rlm::now_millis(),
    )?;
    let Some(harness) = deps.harness.get() else {
      return Err(::core::convert::Into::into(SessionError::error(
        "the session is not open",
      )));
    };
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
    return Ok(result(
      format!("Recorded the issue with {tool}; the user sees it in the session."),
      [],
      details,
    ));
  }
  if let Some(path) = name.strip_prefix(MCP_PREFIX) {
    let Some((server, tool)) = path
      .split_once('/')
      .filter(|(server, _)| deps.generic_mcp_servers.iter().any(|known| known == server))
    else {
      return Ok(failure(
                format!("No MCP server of this session has the tool {name}; call {DYN_TOOL_NAME} without a name to list them."),
                details,
            ));
    };
    let failed =
      |error: &dyn std::fmt::Display, details| failure(format!("{name} failed: {error}"), details);
    let allowed = crate::execution::editor_permission::allows(
      deps.editor_permission.clone(),
      format!("{}:mcp", api.call_id()),
      Some(api.call_id().to_owned()),
      name.to_owned(),
      vec![eukhe_types::effects::EffectClass::Unknown],
    )
    .await;
    if !allowed {
      return Ok(failure(
        format!(
          "{name} did not run: {}.",
          crate::execution::editor_permission::EDITOR_REFUSED
        ),
        details,
      ));
    }
    return Ok(match kernel_manager(&deps, &*api, &cx).await {
      Err(error) => failed(&error, details),
      Ok(manager) => match manager
        .mcp_tool_call(server, tool, &Value::Object(arguments), MCP_TIMEOUT_MS)
        .await
      {
        Ok(Value::String(text)) => result(text, [], details),
        Ok(value) => result(value.to_string(), [], details),
        Err(error) => failed(&error, details),
      },
    });
  }
  let Some(tool) = deps.tool_surface.tool(name) else {
    return Ok(failure(
      format!("No dynamic tool is named {name}; call {DYN_TOOL_NAME} without a name to list them."),
      details,
    ));
  };
  let declared = tool.tool();
  if let Some(prepare) = &tool.prepare_arguments {
    arguments = take_arguments(&mut prepare(Value::Object(arguments))?);
  }
  let checked = validate_tool_arguments(
    &declared,
    &ToolCall {
      name: declared.name.clone(),
      arguments,
      ..ToolCall::default()
    },
  );
  match checked {
    Ok(arguments) => (tool.execute)(arguments, api, cx).await,
    Err(error) => Ok(failure(
      format!("Invalid arguments for {name}: {error}"),
      details,
    )),
  }
}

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
        let Some(deps) = deps else {
          return Err(::core::convert::Into::into(SessionError::error(
            "the session is closed",
          )));
        };
        call(deps, params, api, cx).await
      }
    },
  );
  Arc::new(Extension {
    tools: vec![define_tool(tool)],
    ..Extension::named(DYN_EXTENSION)
  })
}
