pub(crate) mod batch;
mod batch_doc;
pub(crate) mod command;
mod globals;
mod kernel_batch;
mod meta;
mod migration;
mod run_doc;
mod run_task;
mod schema;
mod size;
pub(crate) mod swarm;
pub(crate) mod tree;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod migration_tests;

use std::sync::Arc;

use eukhe_ai::typebox::{Options, TSchema, Type};
use eukhe_chord::context::Context;
use eukhe_chord::json::to_json;
use eukhe_durable::codemode::sandbox::{CodemodeSandbox, CodemodeSandboxOptions};
use eukhe_durable::codemode::{ClassifierDefault, CodemodeModels, CodemodeToolOptions};
use eukhe_durable::harness::define::{define_extension, define_tool};
use eukhe_durable::harness::types::{
  Extension, ToolCaller, ToolExecutionApi, ToolExecutionApiExt, ToolExecutionResult,
  ToolRegistration, ToolReplay,
};
use eukhe_durable::harness::Harness;
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::ConversationId;
use eukhe_types::pi_ai::{JsonValue as PiJsonValue, TextContent, UserContentBlock};
use eukhe_types::workflow::{WorkflowRunState, WorkflowSize};

pub use run_doc::{snapshots, unsettled_run_tasks, unsettled_runs, UnsettledRuns};
pub use size::effective_limits;

use crate::orchestration::children::place_of;
use crate::session::deps::{HarnessCell, HostDeps, HostRequestRegistry, SessionClosing};
use crate::session::settings::EukheSettings;
use globals::WorkflowServices;
use meta::parse_script;
use run_doc::{read_runs, run_task_id, tx_put_run, tx_run, tx_run_of_call, RunRecord};
use run_task::{run_task, RunServices, RunTask, RunTaskInput};

pub const EXTENSION_NAME: &str = "eukhe.workflow";
pub const WORKFLOW_TOOL_NAME: &str = "workflow";
pub const WORKFLOW_MODULE_VERSION: u32 = 4;

const WORKFLOW_DESCRIPTION: &str = include_str!("../../session/prompts/layers/workflow.md");
const PRELUDE: &str = include_str!("prelude.js");
const NO_RUNTIME: &str =
  "dynamic workflows need the eukhe daemon: this session has no subagent runtime";

struct Shared {
  settings: Arc<EukheSettings>,
  has_runtime: bool,
  writable: bool,
  task: RunTask,
}

#[must_use]
pub fn extension(deps: &Arc<HostDeps>) -> Arc<Extension> {
  install(&WorkflowConfig {
    host_requests: deps.host_requests.clone(),
    harness: deps.harness.clone(),
    settings: Arc::clone(&deps.settings),
    has_runtime: deps.children.is_some(),
    writable: place_of(&deps.role, deps.shape).is_some_and(|place| !place.scope.is_empty()),
    closing: deps.closing.clone(),
  })
}

pub(crate) struct WorkflowConfig {
  pub(crate) host_requests: HostRequestRegistry,
  pub(crate) harness: HarnessCell,
  pub(crate) settings: Arc<EukheSettings>,
  pub(crate) has_runtime: bool,
  pub(crate) writable: bool,
  pub(crate) closing: SessionClosing,
}

pub(crate) fn install(config: &WorkflowConfig) -> Arc<Extension> {
  kernel_batch::register(&config.host_requests, &config.harness);
  let services = Arc::new(WorkflowServices {
    host_requests: config.host_requests.clone(),
    harness: config.harness.clone(),
  });
  let options = CodemodeToolOptions {
    models: CodemodeModels::Excluded,
    classifier: ClassifierDefault::Unset,
    globals: globals::globals(&services),
    ..CodemodeToolOptions::new(CodemodeSandbox::new(CodemodeSandboxOptions::default()))
  };
  let task = run_task(&Arc::new(RunServices {
    options: Arc::new(options),
    harness: config.harness.clone(),
    closing: config.closing.clone(),
  }));
  let erased = task.erase();
  let shared = Arc::new(Shared {
    settings: Arc::clone(&config.settings),
    has_runtime: config.has_runtime,
    writable: config.writable,
    task,
  });
  define_extension(Extension {
    tools: vec![workflow_tool(shared)],
    tasks: vec![erased],
    ..Extension::named(EXTENSION_NAME)
  })
}

fn described(description: &str) -> Options {
  Options::new().set("description", description)
}

fn parameters() -> TSchema {
  let fields: Vec<(&str, TSchema)> = vec![
    (
      "script",
      Type::string_with(described("Workflow script; meta first.")),
    ),
    (
      "args",
      Type::optional(Type::string_with(described(
        "The user's request, read as `args`.",
      ))),
    ),
    (
      "size",
      Type::optional(Type::string_with(described(
        "`small`|`medium`|`large`; default: `workflow.size` setting.",
      ))),
    ),
    (
      "resume",
      Type::optional(Type::string_with(described(
        "Earlier run id; unchanged agents reuse their answers.",
      ))),
    ),
  ];
  Type::object(fields)
}

fn workflow_tool(shared: Arc<Shared>) -> Arc<ToolRegistration> {
  let mut tool = ToolRegistration::new(
    WORKFLOW_TOOL_NAME,
    WORKFLOW_DESCRIPTION,
    parameters(),
    move |args: PiJsonValue, api: Arc<dyn ToolExecutionApi>, cx: Context| {
      let shared = Arc::clone(&shared);
      async move { execute(&shared, &args, &api, &cx).await }
    },
  );
  tool.callers = Some(vec![ToolCaller::Model]);
  tool.replay = Some(ToolReplay::Safe);
  define_tool(tool)
}

fn optional_text<'a>(args: &'a PiJsonValue, key: &str) -> SessionResult<Option<&'a str>> {
  crate::execution::rlm::optional(args.get(key), PiJsonValue::as_str, || {
    SessionError::type_error(format!("workflow {key} must be a string"))
  })
}

fn non_blank(value: &PiJsonValue) -> Option<String> {
  value
    .as_str()
    .map(str::trim)
    .filter(|text| !text.is_empty())
    .map(str::to_owned)
}

#[expect(
  clippy::cast_precision_loss,
  reason = "epoch milliseconds stay below 2^53"
)]
fn now_ms() -> f64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0.0, |elapsed| elapsed.as_millis() as f64)
}

fn source(record: &RunRecord, writable: bool, request: &str, body: &str) -> String {
  let request = serde_json::Value::String(request.to_owned());
  format!(
        "// eukhe workflow v{WORKFLOW_MODULE_VERSION}\nconst args = {request};\nconst __wfLimits = Object.freeze({{ size: \"{size}\", concurrency: {concurrency}, writers: {writers} }});\n{PRELUDE}\nconst __wfResult = await (async () => {{\n{body}\n}})();\nawait __wfSettled();\nreturn __wfResult;",
        size = record.size.as_str(),
        concurrency = record.concurrency.max(1),
        writers = if writable { record.concurrency.max(1) } else { 0 },
    )
}

fn started(run_id: &str, record: &RunRecord) -> SessionResult<ToolExecutionResult> {
  let text = format!(
        "workflow run {run_id} ({name}): started in the background. Watch it with /workflows. Its result arrives as a [job-settled job:workflow-{run_id} ...] message that starts a new turn. Do not poll for it: do the other work first; when only this result remains, tell the user the run started and end your turn, then resume the task when the result arrives.",
        name = record.meta.name
    );
  let details = serde_json::json!({ "status": "detached", "run": run_id });
  Ok(ToolExecutionResult {
    output: Some(vec![UserContentBlock::Text(TextContent::new(text))]),
    details: Some(to_json(&details)?),
    ..ToolExecutionResult::default()
  })
}

async fn execute(
  shared: &Shared,
  args: &PiJsonValue,
  api: &Arc<dyn ToolExecutionApi>,
  cx: &Context,
) -> SessionResult<ToolExecutionResult> {
  if !shared.has_runtime {
    return Err(SessionError::error(NO_RUNTIME));
  }
  let Some(script) = optional_text(args, "script")? else {
    return Err(::core::convert::Into::into(SessionError::type_error(
      "workflow expects a script string",
    )));
  };
  let request = optional_text(args, "args")?.unwrap_or_default().to_owned();
  let requested = optional_text(args, "size")?
    .map(|name| {
      WorkflowSize::parse(name.trim()).ok_or_else(|| {
        SessionError::type_error(format!(
          "workflow size must be small, medium, or large, not {name}"
        ))
      })
    })
    .transpose()?;
  let resume = optional_text(args, "resume")?
    .map(str::trim)
    .filter(|run| !run.is_empty())
    .map(str::to_owned);
  let parsed = parse_script(script).map_err(|error| SessionError::type_error(error.to_string()))?;
  let default_size = shared.settings.manager().get_workflow_size();
  let max = shared.settings.manager().get_subagent_max_concurrency();
  let call_task = api.task_id().to_string();
  let conversation_id = api.conversation_id();
  let definition = shared.task.as_definition_ref();
  let writable = shared.writable;
  let (run_id, record) = api
    .commit(
      move |tx| async move {
        if let Some(found) = tx_run_of_call(&tx, conversation_id, &call_task).await? {
          return Ok(found);
        }
        if let Some(from) = &resume {
          if tx_run(&tx, conversation_id, from).await?.is_none() {
            return Err(SessionError::type_error(format!(
              "workflow resume: no run {from} in this conversation"
            )));
          }
        }
        let (_, swarm) =
          crate::orchestration::autonomous::open_doc(&tx, &swarm::SWARM, conversation_id).await?;
        let size = requested.unwrap_or_else(|| swarm.default_size(default_size));
        let limits = swarm.limits(size, max);
        let mut record = RunRecord::start(parsed.meta, size, limits, now_ms(), resume, call_task);
        let input = RunTaskInput::Run {
          code: source(&record, writable, &request, &parsed.body),
        };
        let run =
          run_task::create_background_task(&tx, definition, conversation_id, &input).await?;
        let run_id = run.to_string();
        tx_put_run(&tx, conversation_id, &run_id, &mut record).await?;
        Ok((run_id, record))
      },
      cx,
    )
    .await?;
  started(&run_id, &record)
}

pub(crate) async fn cancel_agents(
  harness: &Harness,
  conversation_id: ConversationId,
  run_id: &str,
  cx: &Context,
) -> anyhow::Result<()> {
  let runs = read_runs(harness, conversation_id, cx).await?;
  let Some(record) = runs.runs.get(run_id) else {
    return Ok(());
  };
  for agent in record.agents.values() {
    for name in agent.child_names() {
      crate::orchestration::children::cancel_child(harness, conversation_id, name, cx).await?;
    }
  }
  Ok(())
}

pub(crate) async fn return_batches(
  harness: &Harness,
  conversation_id: ConversationId,
  run_id: &str,
  cx: &Context,
) -> anyhow::Result<()> {
  let runs = read_runs(harness, conversation_id, cx).await?;
  let keys = {
    let Some(record) = runs.runs.get(run_id) else {
      return Ok(());
    };
    record.batch_keys(run_id)
  };
  if keys.is_empty() {
    return Ok(());
  }
  let Some(conversation) = harness.conversation(conversation_id, cx).await? else {
    return Err(::core::convert::Into::into(anyhow::anyhow!(
      "conversation {conversation_id} does not exist"
    )));
  };
  let cancelled = keys;
  conversation
    .commit(
      move |tx| async move { batch_doc::tx_cancel(&tx, conversation_id, &cancelled).await },
      cx,
    )
    .await?;
  Ok(())
}

/// # Errors
pub async fn cancel_run(
  harness: &Harness,
  conversation_id: ConversationId,
  run_id: &str,
  cx: &Context,
) -> anyhow::Result<bool> {
  let runs = read_runs(harness, conversation_id, cx).await?;
  let Some(record) = runs.runs.get(run_id) else {
    return Ok(false);
  };
  if record.state.is_terminal() {
    return Ok(false);
  }
  harness.abort_task(run_task_id(run_id)?, cx).await?;
  cancel_agents(harness, conversation_id, run_id, cx).await?;
  let Some(conversation) = harness.conversation(conversation_id, cx).await? else {
    return Err(::core::convert::Into::into(anyhow::anyhow!(
      "conversation {conversation_id} does not exist"
    )));
  };
  let run_id = run_id.to_owned();
  conversation
    .commit(
      move |tx| async move {
        if let Some(mut record) = tx_run(&tx, conversation_id, &run_id).await? {
          record.finish(WorkflowRunState::Cancelled);
          tx_put_run(&tx, conversation_id, &run_id, &mut record).await?;
        }
        Ok(())
      },
      cx,
    )
    .await?;
  Ok(true)
}
