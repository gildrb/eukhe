use std::io::Write;
use std::sync::Arc;

use eukhe_ai::models::{create_models, CreateModelsOptions};
use eukhe_ai::typebox::Type;
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_chord::json::{to_json, JsonObject, JsonValue};
use eukhe_durable::harness::agent::AGENT_DOC;
use eukhe_durable::harness::define::{define_extension, define_tool, section};
use eukhe_durable::harness::registry::create_registry;
use eukhe_durable::harness::types::{
  AgentChange, ConversationStreamOptions, Extension, ExtensionsChange, FieldChange, HarnessOptions,
  HarnessSettings, LiveSettings, ModelRef, PartialRetryPolicy, ToolExecutionMode,
  ToolExecutionResult, ToolRegistration, ToolsChange,
};
use eukhe_durable::harness::{Conversation, Harness, RootOptions};
use eukhe_durable::session::SessionResult;
use eukhe_durable::storage::MemoryStorage;
use eukhe_durable::types::DocumentReaderExt;
use eukhe_types::pi_ai::{ModelThinkingLevel, TextContent, UserContentBlock};
use futures::FutureExt;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

struct Snippet(String);

fn example_tool(name: &str, description: &str) -> Arc<ToolRegistration> {
  let label = name.to_owned();
  define_tool(
    ToolRegistration::new(
      name,
      description,
      Type::object([("path", Type::string())]),
      move |args, _api, _cx| {
        let label = label.clone();
        async move {
          let path = args
            .get("path")
            .and_then(|path| path.as_str())
            .unwrap_or_default();
          Ok(ToolExecutionResult {
            output: Some(vec![UserContentBlock::Text(TextContent::new(format!(
              "{label} {path}"
            )))]),
            ..ToolExecutionResult::default()
          })
        }
      },
    )
    .with_extra(Snippet(format!("Use {name} for files."))),
  )
}

#[tokio::main]
async fn main() -> Result<(), BoxError> {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let key = std::env::var("OPENAI_API_KEY").ok();
  run(&mut std::io::stdout(), &args, key.as_deref()).await
}

fn show(value: Option<Arc<JsonObject>>) -> String {
  value.map_or_else(
    || "undefined".to_owned(),
    |object| JsonValue::Object(object).to_string(),
  )
}

async fn tools(root: &Conversation, context: &Context) -> SessionResult<JsonValue> {
  let agent = root.agent(context).await?;
  Ok(JsonValue::from(
    agent
      .tools
      .iter()
      .map(|tool| JsonValue::from(tool.name.as_str()))
      .collect::<Vec<_>>(),
  ))
}

fn stream(timeout_ms: f64) -> ConversationStreamOptions {
  ConversationStreamOptions {
    timeout_ms: Some(timeout_ms),
    ..ConversationStreamOptions::default()
  }
}

fn snippets_extension() -> Arc<Extension> {
  define_extension(Extension {
    sections: vec![section(
      "tool_snippets",
      |input, _cx| {
        let text = input
          .agent
          .tools
          .iter()
          .map(|tool| {
            tool
              .extra::<Snippet>()
              .map_or("", |snippet| snippet.0.as_str())
          })
          .collect::<Vec<_>>()
          .join("\n");
        async move { Ok(Some(text)) }.boxed()
      },
      None,
    )],
    ..Extension::named("snippets")
  })
}

/// # Errors
pub async fn run(
  out: &mut (dyn Write + Send),
  _args: &[String],
  _openai_api_key: Option<&str>,
) -> Result<(), BoxError> {
  let context = &*BACKGROUND_CONTEXT;

  let read = example_tool("read", "Read a file");
  let write = example_tool("write", "Write a file");
  let grep = example_tool("grep", "Search files");
  let files = define_extension(Extension {
    tools: vec![Arc::clone(&read), Arc::clone(&write)],
    ..Extension::named("files")
  });
  let search = define_extension(Extension {
    tools: vec![grep],
    ..Extension::named("search")
  });
  let snippets = snippets_extension();

  let registry = create_registry();
  registry.install(Arc::clone(&files))?;
  registry.install(Arc::clone(&search))?;
  registry.install(snippets)?;

  let settings = Arc::new(LiveSettings::new(HarnessSettings {
    stream: Some(stream(60_000.0)),
    retry: Some(PartialRetryPolicy {
      max_retries: Some(5),
      ..PartialRetryPolicy::default()
    }),
    tool_execution: Some(ToolExecutionMode::Sequential),
    ..HarnessSettings::default()
  }));
  let mut options = HarnessOptions::new(
    create_models(CreateModelsOptions::default()),
    Arc::new(registry.clone()),
  );
  options.settings = Some(Arc::clone(&settings) as _);
  let harness = Harness::open(Arc::new(MemoryStorage::new()), options, context).await?;
  let root = harness.root(RootOptions::default(), context).await?;

  writeln!(out, "default tools: {}", tools(&root, context).await?)?;

  root
    .configure(
      AgentChange {
        model: FieldChange::Set(ModelRef {
          provider: "anthropic".to_owned(),
          model_id: "claude-sonnet-4-5".to_owned(),
        }),
        thinking_level: FieldChange::Set(ModelThinkingLevel::High),
        tools: FieldChange::Set(ToolsChange::Exactly(vec![write, read])),
        ..AgentChange::default()
      },
      context,
    )
    .await?;
  let stored = harness.snapshot(&AGENT_DOC, root.id(), context).await?;
  writeln!(out, "stored: {}", show(stored))?;
  let agent = root.agent(context).await?;
  let model = agent.model.as_ref().map(to_json).transpose()?;
  writeln!(
    out,
    "model: {} thinking: {} tools: {}",
    model.map_or_else(|| "undefined".to_owned(), |model| model.to_string()),
    agent.thinking_level,
    tools(&root, context).await?
  )?;

  root
    .configure(
      AgentChange {
        extensions: FieldChange::Set(ExtensionsChange::Edit {
          add: None,
          remove: Some(vec![Arc::clone(&search)]),
        }),
        tools: FieldChange::Clear,
        ..AgentChange::default()
      },
      context,
    )
    .await?;
  writeln!(out, "without search: {}", tools(&root, context).await?)?;

  root
    .configure(
      AgentChange {
        extensions: FieldChange::Set(ExtensionsChange::Exactly(vec![Arc::clone(&files), search])),
        ..AgentChange::default()
      },
      context,
    )
    .await?;
  registry.uninstall(&files)?;
  writeln!(out, "files uninstalled: {}", tools(&root, context).await?)?;
  registry.install(files)?;
  writeln!(out, "files reinstalled: {}", tools(&root, context).await?)?;

  settings.update(|settings| settings.stream = Some(stream(120_000.0)));

  harness.close(context).await?;
  Ok(())
}
