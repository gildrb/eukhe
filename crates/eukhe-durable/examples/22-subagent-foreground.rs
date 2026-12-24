use std::collections::HashSet;
use std::future::Future;
use std::io::Write;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use eukhe_ai::models::{create_models, CreateModelsOptions};
use eukhe_ai::providers::faux::{
  faux_assistant_message, faux_provider, faux_text, faux_tool_call, FauxAssistantMessageOptions,
  RegisterFauxProviderOptions,
};
use eukhe_ai::providers::openai::openai_provider;
use eukhe_ai::typebox::{Options, Type};
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_chord::json::JsonValue as DurableJson;
use eukhe_durable::entries::ASSISTANT_ENTRY;
use eukhe_durable::harness::agent::configure;
use eukhe_durable::harness::define::{define_extension, define_tool};
use eukhe_durable::harness::registry::create_registry;
use eukhe_durable::harness::types::{
  AgentChange, Extension, ExtensionsChange, FieldChange, HarnessOptions, InputSubmissionDraft,
  ModelRef, ToolExecutionApi, ToolExecutionApiExt, ToolExecutionResult, ToolRegistration,
  ToolReplay,
};
use eukhe_durable::harness::{
  watch_events, AgentEvent, AgentEventBatch, Conversation, ConversationEntryQuery, Harness,
  RootOptions,
};
use eukhe_durable::session::{SessionError, SessionResult, WatchListenerError};
use eukhe_durable::storage::MemoryStorage;
use eukhe_durable::types::{
  ConversationId, ConversationOwnership, ConversationQuery, EntryId, SubmissionStatus,
};
use eukhe_types::pi_ai::{
  AssistantContentBlock, AssistantMessage, ContentBlockText, JsonObject, JsonValue, Message,
  StopReason, TextContent, UserContent, UserContentBlock,
};
use futures::future::BoxFuture;
use futures::FutureExt;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::sync::watch;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

#[tokio::main]
async fn main() -> Result<(), BoxError> {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let key = std::env::var("OPENAI_API_KEY").ok();
  run(&mut std::io::stdout(), &args, key.as_deref()).await
}

/// # Errors
pub async fn run(
  out: &mut (dyn Write + Send),
  _args: &[String],
  openai_api_key: Option<&str>,
) -> Result<(), BoxError> {
  let (print, mut lines) = unbounded_channel::<String>();
  drain(out, &mut lines, foreground(print, openai_api_key.is_some())).await
}

async fn drain(
  out: &mut (dyn Write + Send),
  lines: &mut UnboundedReceiver<String>,
  work: impl Future<Output = Result<(), BoxError>>,
) -> Result<(), BoxError> {
  tokio::pin!(work);
  let result = loop {
    tokio::select! {
        biased;
        Some(line) = lines.recv() => writeln!(out, "{line}")?,
        result = &mut work => break result,
    }
  };
  while let Ok(line) = lines.try_recv() {
    writeln!(out, "{line}")?;
  }
  result
}

fn text_of(message: &AssistantMessage) -> String {
  message
    .content
    .iter()
    .filter_map(AssistantContentBlock::text_block)
    .collect()
}

async fn answer_text(
  api: &Arc<dyn ToolExecutionApi>,
  answer: EntryId,
  call_context: &Context,
) -> SessionResult<String> {
  let entry = api
    .commit(
      move |tx| async move { tx.typed_entry(&ASSISTANT_ENTRY, answer).await },
      call_context,
    )
    .await?;
  match entry
    .as_ref()
    .and_then(|entry| entry.entry().model.as_ref())
    .and_then(|model| model.first())
  {
    Some(Message::Assistant(message)) => Ok(text_of(message)),
    _ => Err(SessionError::error(format!(
      "Entry {answer} is not an assistant answer"
    ))),
  }
}

fn details(conversation_id: ConversationId) -> SessionResult<DurableJson> {
  DurableJson::parse(&format!(r#"{{"conversationId":{conversation_id}}}"#))
    .map_err(SessionError::other)
}

static SUBAGENT: LazyLock<Arc<Extension>> = LazyLock::new(subagent_extension);

fn subagent_extension() -> Arc<Extension> {
  let mut tool = ToolRegistration::new(
    "subagent",
    "Delegate a self-contained task to a subagent and get its answer back.",
    Type::object([(
      "task",
      Type::string_with(Options::new().set("description", "What the subagent should do")),
    )]),
    |args: JsonValue, api: Arc<dyn ToolExecutionApi>, call_context: Context| async move {
      let task = args
        .get("task")
        .and_then(JsonValue::as_str)
        .unwrap_or_default()
        .to_owned();
      let task_id = api.task_id();
      let extension = Arc::clone(&SUBAGENT);
      let child = api
        .commit(
          move |tx| async move {
            let query = ConversationQuery {
              owner_task_id: Some(task_id),
              ..ConversationQuery::default()
            };
            if let Some(existing) = tx.scan_conversations(query, 1, None).await?.items.first() {
              return Ok(existing.id);
            }
            let created = tx
              .create_conversation(ConversationOwnership::Task { task_id })
              .await?;
            configure(
              &tx,
              created.id,
              &AgentChange {
                extensions: FieldChange::Set(ExtensionsChange::Edit {
                  add: None,
                  remove: Some(vec![extension]),
                }),
                ..AgentChange::default()
              },
            )
            .await?;
            Ok(created.id)
          },
          &call_context,
        )
        .await?;
      api.details(details(child)?, &call_context).await?;

      let handle = api
        .conversation(child, &call_context)
        .await?
        .ok_or_else(|| SessionError::error(format!("Conversation {child} not found")))?;
      let request = InputSubmissionDraft {
        request_id: Some(format!("subagent:{task_id}")),
        content: UserContent::Text(task),
        when_busy: None,
        origin: eukhe_types::input_origin::InputOrigin::User,
        entry: None,
      };
      let settled = handle
        .submit(request, &call_context)
        .await?
        .wait(&call_context)
        .await?;
      let Some(answer) = settled.state.answer() else {
        let status = match settled.state.status() {
          SubmissionStatus::Queued => "queued",
          SubmissionStatus::Placed => "placed",
          SubmissionStatus::Done => "done",
          SubmissionStatus::Unanswered => "unanswered",
        };
        return Err(SessionError::error(format!("Subagent failed: {status}")));
      };
      let text = answer_text(&api, answer, &call_context).await?;
      Ok(ToolExecutionResult {
        output: Some(vec![UserContentBlock::Text(TextContent::new(text))]),
        details: Some(details(child)?),
        ..ToolExecutionResult::default()
      })
    },
  );
  tool.replay = Some(ToolReplay::Safe);
  define_extension(Extension {
    tools: vec![define_tool(tool)],
    ..Extension::named("subagent")
  })
}

fn print_event(print: &UnboundedSender<String>, indent: &str, event: &AgentEvent) {
  let line = match event {
    AgentEvent::MessageEnd { entry } if entry.kind == "pi.assistant" => {
      match entry.model.as_ref().and_then(|model| model.first()) {
        Some(Message::Assistant(message)) => {
          let text = text_of(message);
          (!text.is_empty()).then(|| format!("{indent}assistant: {text}"))
        }
        _ => None,
      }
    }
    AgentEvent::ToolExecutionStart { call, args } => Some(format!(
      "{indent}tool {}({})",
      call.tool_name,
      serde_json::to_string(args).unwrap_or_default()
    )),
    _ => None,
  };
  if let Some(line) = line {
    let _ = print.send(line);
  }
}

#[derive(Clone)]
struct Ui {
  harness: Harness,
  print: UnboundedSender<String>,
  attached: Arc<Mutex<HashSet<ConversationId>>>,
  printed: Arc<watch::Sender<Option<EntryId>>>,
}

impl Ui {
  fn attach(&self, id: ConversationId, indent: String) -> BoxFuture<'static, SessionResult<()>> {
    let ui = self.clone();
    async move {
      ui.attached
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(id);
      let stream = watch_events(&ui.harness, id, &BACKGROUND_CONTEXT).await?;
      let listener_ui = ui.clone();
      stream.start(Arc::new(move |events: AgentEventBatch, _| {
        let (ui, indent) = (listener_ui.clone(), indent.clone());
        async move {
          for event in events.iter() {
            print_event(&ui.print, &indent, event);
            if let AgentEvent::MessageEnd { entry } = event {
              ui.printed
                .send_modify(|last| *last = (*last).max(Some(entry.id)));
            }
            let AgentEvent::ToolExecutionUpdate {
              details: Some(details),
              ..
            } = event
            else {
              continue;
            };
            let Some(child) = details
              .get("conversationId")
              .and_then(DurableJson::as_u64)
              .map(ConversationId::from_number)
            else {
              continue;
            };
            let known = ui
              .attached
              .lock()
              .unwrap_or_else(PoisonError::into_inner)
              .contains(&child);
            if !known {
              ui.attach(child, format!("{indent}  "))
                .await
                .map_err(|error| Arc::new(error) as WatchListenerError)?;
            }
          }
          Ok(())
        }
        .boxed()
      }))?;
      Ok(())
    }
    .boxed()
  }
}

async fn foreground(print: UnboundedSender<String>, openai: bool) -> Result<(), BoxError> {
  let context = &*BACKGROUND_CONTEXT;
  let models = create_models(CreateModelsOptions::default());
  let mut model = ModelRef {
    provider: "openai".to_owned(),
    model_id: "gpt-6-sol".to_owned(),
  };
  if openai {
    models.set_provider(openai_provider());
  } else {
    let faux = faux_provider(RegisterFauxProviderOptions::default());
    models.set_provider(faux.provider.clone());
    model = ModelRef {
      provider: "faux".to_owned(),
      model_id: "faux-1".to_owned(),
    };
    let mut task = JsonObject::new();
    task.insert(
      "task".to_owned(),
      JsonValue::from("Name three prime numbers."),
    );
    let delegate = faux_tool_call("subagent", task, Some("call-1".to_owned()));
    faux.set_responses(vec![
      faux_assistant_message(
        vec![delegate],
        FauxAssistantMessageOptions {
          stop_reason: Some(StopReason::ToolUse),
          ..FauxAssistantMessageOptions::default()
        },
      )
      .into(),
      faux_assistant_message(
        vec![faux_text("2, 3, and 5.")],
        FauxAssistantMessageOptions::default(),
      )
      .into(),
      faux_assistant_message(
        vec![faux_text("The subagent says: 2, 3, and 5.")],
        FauxAssistantMessageOptions::default(),
      )
      .into(),
    ]);
  }
  let registry = create_registry();
  registry.install(Arc::clone(&SUBAGENT))?;
  let harness = Harness::open(
    Arc::new(MemoryStorage::new()),
    HarnessOptions::new(models, Arc::new(registry)),
    context,
  )
  .await?;
  let root = harness
    .root(
      RootOptions {
        agent: Some(AgentChange {
          model: FieldChange::Set(model),
          ..AgentChange::default()
        }),
        ..RootOptions::default()
      },
      context,
    )
    .await?;

  let ui = Ui {
    harness: harness.clone(),
    print,
    attached: Arc::new(Mutex::new(HashSet::new())),
    printed: Arc::new(watch::Sender::new(None)),
  };
  ui.attach(root.id(), String::new()).await?;

  let submission = root
    .submit(
      InputSubmissionDraft {
        request_id: None,
        content: UserContent::Text(
          "Use the subagent tool to find three prime numbers, then tell me what it said."
            .to_owned(),
        ),
        when_busy: None,
        origin: eukhe_types::input_origin::InputOrigin::User,
        entry: None,
      },
      context,
    )
    .await?;
  submission.wait(context).await?;
  harness.wait_for_idle(context).await?;
  ui.printed_newest(&root, context).await?;
  harness.close(context).await?;
  Ok(())
}

impl Ui {
  async fn printed_newest(&self, conversation: &Conversation, cx: &Context) -> SessionResult<()> {
    let newest = conversation
      .entries(ConversationEntryQuery::default(), 20, None, cx)
      .await?
      .items
      .into_iter()
      .find(|entry| entry.model.as_ref().is_some_and(|model| !model.is_empty()));
    if let Some(entry) = newest {
      let _ = self
        .printed
        .subscribe()
        .wait_for(|last| *last >= Some(entry.id))
        .await;
    }
    Ok(())
  }
}
