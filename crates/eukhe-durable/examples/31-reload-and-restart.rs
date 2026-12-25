use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_ai::models::{create_models, CreateModelsOptions, Models};
use eukhe_ai::providers::faux::{
  faux_assistant_message, faux_provider, faux_tool_call, FauxAssistantMessageOptions,
  FauxResponseStep, RegisterFauxProviderOptions,
};
use eukhe_ai::typebox::{TSchema, Type};
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_durable::entries::TOOL_RESULT_ENTRY;
use eukhe_durable::harness::define::{define_extension, define_tool};
use eukhe_durable::harness::registry::{create_registry, Registry};
use eukhe_durable::harness::types::{
  AgentChange, Extension, ExtensionsChange, FieldChange, HarnessOptions, InputSubmissionDraft,
  ModelRef, ToolExecutionResult, ToolRegistration,
};
use eukhe_durable::harness::{Conversation, ConversationEntryQuery, Harness, RootOptions};
use eukhe_durable::storage::jsonl::{open_native_jsonl_storage, JsonlStorageOptions};
use eukhe_types::pi_ai::{Message, StopReason, TextContent, UserContentBlock};
use tokio::sync::{oneshot, watch};

type BoxError = Box<dyn std::error::Error + Send + Sync>;

#[tokio::main]
async fn main() -> Result<(), BoxError> {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let key = std::env::var("OPENAI_API_KEY").ok();
  run(&mut std::io::stdout(), &args, key.as_deref()).await
}

struct Gate {
  started: Mutex<Option<oneshot::Sender<()>>>,
  open: watch::Sender<bool>,
}

fn load_versioned(version: &str, gate: &Arc<Gate>) -> Arc<Extension> {
  let version = version.to_owned();
  let gate = Arc::clone(gate);
  define_extension(Extension {
    tools: vec![define_tool(ToolRegistration::new(
      "version",
      "Report the tool's code version",
      Type::object(Vec::<(String, TSchema)>::new()),
      move |_, _, _| {
        if let Some(started) = gate
          .started
          .lock()
          .unwrap_or_else(PoisonError::into_inner)
          .take()
        {
          let _ = started.send(());
        }
        let mut open = gate.open.subscribe();
        let version = version.clone();
        async move {
          let _ = open.wait_for(|open| *open).await;
          Ok(ToolExecutionResult {
            output: Some(vec![UserContentBlock::Text(TextContent::new(version))]),
            ..ToolExecutionResult::default()
          })
        }
      },
    ))],
    ..Extension::named("versioned")
  })
}

fn call_version() -> FauxResponseStep {
  faux_assistant_message(
    faux_tool_call("version", serde_json::Map::new(), None),
    FauxAssistantMessageOptions {
      stop_reason: Some(StopReason::ToolUse),
      ..FauxAssistantMessageOptions::default()
    },
  )
  .into()
}

fn done() -> FauxResponseStep {
  faux_assistant_message("Done.", FauxAssistantMessageOptions::default()).into()
}

async fn open(
  directory: &Path,
  models: &Models,
  registry: &Registry,
  cx: &Context,
) -> Result<Harness, BoxError> {
  let directory = directory.join("session");
  let directory = directory.to_str().ok_or("temp path is not UTF-8")?;
  let storage = open_native_jsonl_storage(directory, cx, JsonlStorageOptions::default()).await?;
  let options = HarnessOptions::new(models.clone(), Arc::new(registry.clone()));
  Ok(Harness::open(Arc::new(storage), options, cx).await?)
}

async fn last_result(root: &Conversation, cx: &Context) -> Result<String, BoxError> {
  let page = root
    .entries(ConversationEntryQuery::default(), 10, None, cx)
    .await?;
  let result = page
    .items
    .iter()
    .find(|entry| TOOL_RESULT_ENTRY.is(Some(entry)))
    .and_then(|entry| entry.model.as_ref()?.first());
  let Some(Message::ToolResult(result)) = result else {
    return Err("no tool result".into());
  };
  Ok(
    result
      .content
      .iter()
      .map(|part| match part {
        UserContentBlock::Text(text) => text.text.as_ref(),
        UserContentBlock::Image(_) => "",
      })
      .collect(),
  )
}

async fn tools(root: &Conversation, cx: &Context) -> Result<String, BoxError> {
  let names: Vec<String> = root
    .agent(cx)
    .await?
    .tools
    .iter()
    .map(|tool| tool.name.clone())
    .collect();
  Ok(serde_json::to_string(&names)?)
}

/// # Errors
pub async fn run(
  out: &mut (dyn Write + Send),
  _args: &[String],
  _openai_api_key: Option<&str>,
) -> Result<(), BoxError> {
  let cx: &Context = &BACKGROUND_CONTEXT;
  let gate = Arc::new(Gate {
    started: Mutex::new(None),
    open: watch::channel(true).0,
  });

  let faux = faux_provider(RegisterFauxProviderOptions::default());
  let models = create_models(CreateModelsOptions::default());
  models.set_provider(faux.provider.clone());
  faux.set_responses(vec![call_version(), done(), call_version(), done()]);

  let directory = tempfile::Builder::new()
    .prefix("pi-durable-reload-")
    .tempdir()?;

  let registry = create_registry();
  registry.install(load_versioned("v1", &gate))?;
  let harness = open(directory.path(), &models, &registry, cx).await?;
  let root = harness
    .root(
      RootOptions {
        agent: Some(AgentChange {
          model: FieldChange::Set(ModelRef {
            provider: "faux".to_owned(),
            model_id: "faux-1".to_owned(),
          }),
          extensions: FieldChange::Set(ExtensionsChange::Exactly(vec![load_versioned(
            "v1", &gate,
          )])),
          ..AgentChange::default()
        }),
        ..RootOptions::default()
      },
      cx,
    )
    .await?;

  gate.open.send_replace(false);
  let (started, running) = oneshot::channel();
  *gate.started.lock().unwrap_or_else(PoisonError::into_inner) = Some(started);
  let submission = root
    .submit(InputSubmissionDraft::new("Which version?"), cx)
    .await?;
  running.await?;
  registry.install(load_versioned("v2", &gate))?;
  gate.open.send_replace(true);
  submission.wait(cx).await?;
  writeln!(
    out,
    "call running during the reload: {}",
    last_result(&root, cx).await?
  )?;
  root
    .submit(InputSubmissionDraft::new("And now?"), cx)
    .await?
    .wait(cx)
    .await?;
  writeln!(out, "next call: {}", last_result(&root, cx).await?)?;
  harness.close(cx).await?;

  let registry = create_registry();
  let harness = open(directory.path(), &models, &registry, cx).await?;
  let root = harness.root(RootOptions::default(), cx).await?;
  writeln!(
    out,
    "after restart, before install: {}",
    tools(&root, cx).await?
  )?;
  registry.install(load_versioned("v3", &gate))?;
  writeln!(out, "after install: {}", tools(&root, cx).await?)?;

  harness.close(cx).await?;
  directory.close()?;
  Ok(())
}
