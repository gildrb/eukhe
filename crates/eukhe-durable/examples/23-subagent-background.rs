use std::future::Future;
use std::io::{IsTerminal, Write};
use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use eukhe_ai::models::{create_models, CreateModelsOptions, Models};
use eukhe_ai::providers::faux::{
  faux_assistant_message, faux_provider, faux_text, faux_tool_call, FauxAssistantMessageOptions,
  FauxResponseStep, RegisterFauxProviderOptions,
};
use eukhe_ai::providers::openai::openai_provider;
use eukhe_ai::typebox::Type;
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_chord::json::{from_json, to_json, JsonValue as DurableJson};
use eukhe_durable::documents::{ConversationDoc, DocDefinition};
use eukhe_durable::entries::ASSISTANT_ENTRY;
use eukhe_durable::harness::agent::configure;
use eukhe_durable::harness::define::{define_extension, define_tool};
use eukhe_durable::harness::registry::{create_registry, Registry};
use eukhe_durable::harness::types::{
  AgentChange, ConversationAbortOptions, Extension, ExtensionsChange, FieldChange, HarnessOptions,
  InputSubmissionDraft, ModelRef, ToolExecutionApi, ToolExecutionApiExt, ToolExecutionResult,
  ToolRegistration, ToolReplay, WhenBusy,
};
use eukhe_durable::harness::{
  watch_events, AgentEvent, AgentEventBatch, AgentEventStream, Conversation,
  ConversationEntryQuery, Harness, RootOptions, LIVE_DOC,
};
use eukhe_durable::session::{SessionError, SessionResult, Tx};
use eukhe_durable::storage::jsonl::{open_native_jsonl_storage, JsonlStorageOptions};
use eukhe_durable::tasks::{define_task, NextTaskState, Task, TaskDefinition};
use eukhe_durable::types::{
  ConversationId, ConversationOwnership, DocumentReaderExt, EntryId, JsonObject, LatestFork,
  TaskId, TaskOptions, TaskOutcome, TaskOwnership,
};
use eukhe_types::pi_ai::{
  AssistantContentBlock, AssistantMessage, ContentBlockText, IndexMap, JsonObject as PiJsonObject,
  JsonValue as PiJsonValue, Message, StopReason, TextContent, UserContent, UserContentBlock,
};
use futures::FutureExt;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::sync::watch;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

#[tokio::main]
async fn main() -> Result<(), BoxError> {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let key = std::env::var("OPENAI_API_KEY").ok();
  let style = if std::io::stdout().is_terminal() {
    Style::Color
  } else {
    Style::Plain
  };
  run_styled(&mut std::io::stdout(), &args, key.as_deref(), style).await
}

/// # Errors
pub async fn run(
  out: &mut (dyn Write + Send),
  args: &[String],
  openai_api_key: Option<&str>,
) -> Result<(), BoxError> {
  run_styled(out, args, openai_api_key, Style::Plain).await
}

async fn run_styled(
  out: &mut (dyn Write + Send),
  _args: &[String],
  openai_api_key: Option<&str>,
  style: Style,
) -> Result<(), BoxError> {
  let (print, mut lines) = unbounded_channel::<String>();
  let ui = Ui {
    print,
    style,
    progress: Arc::new(watch::Sender::new(Progress::default())),
  };
  drain(out, &mut lines, background(ui, openai_api_key.is_some())).await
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Subagent {
  conversation_id: ConversationId,
  reported: Vec<EntryId>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SubagentsState {
  agents: IndexMap<String, Subagent>,
  reporters: IndexMap<String, TaskId>,
}

fn subagents_initial() -> SubagentsState {
  SubagentsState::default()
}

static SUBAGENTS: ConversationDoc<SubagentsState> = match ConversationDoc::define(
  DocDefinition {
    kind: "app.subagents",
    version: 1,
    initial: subagents_initial,
    migrate: None,
    checkpoint_when: None,
  },
  LatestFork::Initial,
) {
  Ok(token) => token,
  Err(_) => panic!("invalid app.subagents definition"),
};

async fn subagents_of(
  reader: &(impl DocumentReaderExt + ?Sized),
  id: ConversationId,
  cx: &Context,
) -> SessionResult<SubagentsState> {
  match reader.snapshot(&SUBAGENTS, id, cx).await? {
    Some(value) => from_json(&DurableJson::Object(value)).map_err(SessionError::other),
    None => Ok(SubagentsState::default()),
  }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "camelCase")]
enum AnchorState {
  Done,
}

type AnchorTask = Task<(), AnchorState, (), ()>;

static ANCHOR: LazyLock<AnchorTask> = LazyLock::new(|| {
  define_task(
    TaskDefinition::new(
      "app.subagent-anchor",
      1,
      |(): &()| Ok(AnchorState::Done),
      |_, runtime, task_context| async move {
        runtime
          .commit(|_, _| async { Ok(Some(aborted())) }, &task_context)
          .await
      },
    )
    .phase("done", |_, runtime, task_context| async move {
      runtime
        .commit(|_, _| async { Ok(Some(completed())) }, &task_context)
        .await
    }),
  )
});

fn completed<S>() -> NextTaskState<S, ()> {
  NextTaskState::Terminal {
    outcome: TaskOutcome::Completed { result: () },
  }
}

fn aborted<S>() -> NextTaskState<S, ()> {
  NextTaskState::Terminal {
    outcome: TaskOutcome::Aborted {
      reason: None,
      result: None,
    },
  }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReporterInput {
  name: String,
  conversation_id: ConversationId,
  message: String,
  follow_up: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "camelCase")]
enum ReporterState {
  Deliver,
  Report {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    report: Option<String>,
  },
}

type ReporterTask = Task<ReporterInput, ReporterState, (), ()>;

static REPORTER: LazyLock<ReporterTask> = LazyLock::new(|| {
  define_task(
    TaskDefinition::new(
      "app.subagent-reporter",
      1,
      |_: &ReporterInput| Ok(ReporterState::Deliver),
      |_, runtime, task_context| async move {
        runtime
          .commit(|_, _| async { Ok(Some(aborted())) }, &task_context)
          .await
      },
    )
    .phase("deliver", |reporter, runtime, task_context| async move {
      let ReporterInput {
        name,
        conversation_id,
        message,
        follow_up,
      } = reporter.input;
      let subagent = runtime
        .conversation(conversation_id, &task_context)
        .await?
        .ok_or_else(|| SessionError::error(format!("Conversation {conversation_id} not found")))?;
      let request = InputSubmissionDraft {
        request_id: Some(format!("subagent:{}", reporter.id)),
        content: UserContent::Text(message),
        when_busy: Some(if follow_up {
          WhenBusy::FollowUp
        } else {
          WhenBusy::Steer
        }),
        origin: eukhe_types::input_origin::InputOrigin::User,
        entry: None,
      };
      let submission = subagent.submit(request, &task_context).await?;
      let settled = submission.wait(&task_context).await?;
      let main_id = runtime.conversation_id();
      runtime
        .commit(
          move |tx, _| async move {
            let next = |report: Option<String>| {
              Some(NextTaskState::Running {
                checkpoint: ReporterState::Report { report },
              })
            };
            if let Some(reason) = settled.state.reason() {
              return Ok(next(
                (reason != "aborted").then(|| format!("[subagent {name} failed: {reason}]")),
              ));
            }
            let Some(answer) = settled.state.answer() else {
              return Ok(next(None));
            };
            let reported = tx
              .doc(&SUBAGENTS, main_id)
              .await?
              .child("agents")?
              .child(name.as_str())?
              .child("reported")?;
            let answer_json = to_json(&answer).map_err(SessionError::other)?;
            let already = reported
              .value()?
              .as_array()
              .is_some_and(|ids| ids.contains(&answer_json));
            if already {
              return Ok(next(None));
            }
            reported.push([answer_json])?;
            let entry = tx.typed_entry(&ASSISTANT_ENTRY, answer).await?;
            let text = match entry
              .as_ref()
              .and_then(|entry| entry.entry().model.as_ref())
              .and_then(|model| model.first())
            {
              Some(Message::Assistant(message)) => text_of(message),
              _ => String::new(),
            };
            Ok(next(Some(format!(
              "[subagent {name} answered, no reply needed] {text}"
            ))))
          },
          &task_context,
        )
        .await
    })
    .phase("report", |reporter, runtime, task_context| async move {
      if let ReporterState::Report {
        report: Some(report),
      } = reporter.checkpoint
      {
        let main = runtime
          .conversation(runtime.conversation_id(), &task_context)
          .await?
          .ok_or_else(|| SessionError::error("Main conversation not found"))?;
        let input = InputSubmissionDraft {
          request_id: Some(format!("subagent-report:{}", reporter.id)),
          content: UserContent::Text(report),
          when_busy: Some(WhenBusy::FollowUp),
          origin: eukhe_types::input_origin::InputOrigin::User,
          entry: None,
        };
        main.submit(input, &task_context).await?;
      }
      runtime
        .commit(|_, _| async { Ok(Some(completed())) }, &task_context)
        .await
    }),
  )
});

fn text_of(message: &AssistantMessage) -> String {
  message
    .content
    .iter()
    .filter_map(AssistantContentBlock::text_block)
    .collect()
}

fn background_options(conversation_id: ConversationId) -> TaskOptions {
  TaskOptions {
    ownership: TaskOwnership::Conversation,
    conversation_id: Some(conversation_id),
    background: Some(true),
    abandon_on_restart: None,
  }
}

fn reply(
  text: String,
  name: Option<&str>,
  conversation_id: Option<ConversationId>,
) -> SessionResult<ToolExecutionResult> {
  let details = match (conversation_id, name) {
    (Some(conversation_id), Some(name)) => {
      let mut details = JsonObject::new();
      details.insert("name", DurableJson::from(name));
      details.insert(
        "conversationId",
        to_json(&conversation_id).map_err(SessionError::other)?,
      );
      Some(DurableJson::Object(Arc::new(details)))
    }
    _ => None,
  };
  Ok(ToolExecutionResult {
    output: Some(vec![UserContentBlock::Text(TextContent::new(text))]),
    details,
    ..ToolExecutionResult::default()
  })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubagentArgs {
  action: String,
  name: Option<String>,
  message: Option<String>,
  follow_up: Option<bool>,
}

#[expect(
  clippy::too_many_lines,
  reason = "the tool's actions, in the TS execute's order"
)]
async fn execute_subagent(
  args: SubagentArgs,
  api: Arc<dyn ToolExecutionApi>,
  call_context: Context,
) -> SessionResult<ToolExecutionResult> {
  let SubagentArgs {
    action,
    name,
    message,
    follow_up,
  } = args;
  let registry = subagents_of(&*api, api.conversation_id(), &call_context).await?;

  if action == "status" {
    let names: Vec<String> = match &name {
      None => registry.agents.keys().cloned().collect(),
      Some(name) => vec![name.clone()],
    };
    let mut lines = Vec::new();
    for each in names {
      let Some(found) = registry.agents.get(&each) else {
        continue;
      };
      let busy = api
        .snapshot(&LIVE_DOC, found.conversation_id, &call_context)
        .await?
        .is_some_and(|live| live.get("run").is_some());
      lines.push(format!("{each}: {}", if busy { "working" } else { "idle" }));
    }
    let text = if lines.is_empty() {
      "No subagents.".to_owned()
    } else {
      lines.join("\n")
    };
    return reply(text, name.as_deref(), None);
  }
  let Some(name) = name else {
    return reply(format!("{action} needs a name."), None, None);
  };
  let agent = registry.agents.get(&name).cloned();
  if action != "spawn" && agent.is_none() {
    return reply(format!("No subagent named {name}."), Some(&name), None);
  }

  if action == "stop" {
    if let Some(agent) = agent {
      api
        .conversation(agent.conversation_id, &call_context)
        .await?
        .ok_or_else(|| SessionError::error("Subagent conversation not found"))?
        .abort(ConversationAbortOptions::default(), &call_context)
        .await?;
      return reply(
        format!("Stopped {name}."),
        Some(&name),
        Some(agent.conversation_id),
      );
    }
  }
  let Some(message) = message else {
    return reply(format!("{action} needs a message."), Some(&name), None);
  };

  let (main_id, task_id) = (api.conversation_id(), api.task_id());
  let committed_name = name.clone();
  let result = api
    .commit(
      move |tx: Tx| async move {
        let name = committed_name;
        let state = tx.doc(&SUBAGENTS, main_id).await?;
        let agents = state.child("agents")?;
        if action == "spawn" {
          if agents.has(name.as_str())? {
            return Ok(format!("{name} already exists; use send."));
          }
          let anchor = tx
            .create_task(
              ANCHOR.erase().as_definition_ref(),
              DurableJson::Null,
              background_options(main_id),
            )
            .await?;
          let child = tx
            .create_conversation(ConversationOwnership::Task { task_id: anchor })
            .await?;
          configure(
            &tx,
            child.id,
            &AgentChange {
              extensions: FieldChange::Set(ExtensionsChange::Edit {
                add: None,
                remove: Some(vec![Arc::clone(&SUBAGENT_TOOLS)]),
              }),
              instructions: FieldChange::Set(format!(
                "You are the subagent \"{name}\". Answer the main agent's requests."
              )),
              ..AgentChange::default()
            },
          )
          .await?;
          let created = Subagent {
            conversation_id: child.id,
            reported: Vec::new(),
          };
          agents.set(
            name.as_str(),
            to_json(&created).map_err(SessionError::other)?,
          )?;
        }
        let conversation_id: ConversationId = from_json(&agents.child(name.as_str())?.value()?)
          .map(|agent: Subagent| agent.conversation_id)
          .map_err(SessionError::other)?;
        let input = ReporterInput {
          name: name.clone(),
          conversation_id,
          message,
          follow_up: action == "send" && follow_up == Some(true),
        };
        let reporter = tx
          .create_task(
            REPORTER.erase().as_definition_ref(),
            to_json(&input).map_err(SessionError::other)?,
            background_options(main_id),
          )
          .await?;
        state.child("reporters")?.set(
          task_id.to_string(),
          to_json(&reporter).map_err(SessionError::other)?,
        )?;
        Ok(if action == "send" {
          format!("Sent to {name}.")
        } else {
          format!("Started {name}.")
        })
      },
      &call_context,
    )
    .await?;
  let current = subagents_of(&*api, main_id, &call_context)
    .await?
    .agents
    .get(&name)
    .map(|agent| agent.conversation_id);
  reply(result, Some(&name), current)
}

fn subagent_tool() -> Arc<ToolRegistration> {
  let mut tool = ToolRegistration::new(
        "subagent",
        "Manage persistent subagents that work in the background. Actions: spawn (name, message), send (name, message; \
         followUp: true queues it after the current answer instead of steering), stop (name: aborts its current work), \
         status (name, or all subagents without one). Answers are reported back to you when they arrive.",
        Type::object([
            (
                "action",
                Type::union([
                    Type::literal("spawn"),
                    Type::literal("send"),
                    Type::literal("stop"),
                    Type::literal("status"),
                ]),
            ),
            ("name", Type::optional(Type::string())),
            ("message", Type::optional(Type::string())),
            ("followUp", Type::optional(Type::boolean())),
        ]),
        |args: PiJsonValue, api: Arc<dyn ToolExecutionApi>, call_context: Context| async move {
            let args: SubagentArgs = serde_json::from_value(args).map_err(SessionError::other)?;
            execute_subagent(args, api, call_context).await
        },
    );
  tool.replay = Some(ToolReplay::Unsafe);
  define_tool(tool)
}

static SUBAGENT_TOOLS: LazyLock<Arc<Extension>> = LazyLock::new(|| {
  define_extension(Extension {
    tasks: vec![ANCHOR.erase(), REPORTER.erase()],
    tools: vec![subagent_tool()],
    ..Extension::named("subagent-tools")
  })
});

fn answer(text: &str) -> AssistantMessage {
  faux_assistant_message(
    vec![faux_text(text)],
    FauxAssistantMessageOptions::default(),
  )
}

fn call(input: &[(&str, &str)]) -> AssistantMessage {
  let arguments: PiJsonObject = input
    .iter()
    .map(|(key, value)| ((*key).to_owned(), PiJsonValue::from(*value)))
    .collect();
  faux_assistant_message(
    vec![faux_tool_call("subagent", arguments, None)],
    FauxAssistantMessageOptions {
      stop_reason: Some(StopReason::ToolUse),
      ..FauxAssistantMessageOptions::default()
    },
  )
}

fn blocks_text(blocks: &[UserContentBlock]) -> String {
  blocks
    .iter()
    .filter_map(|part| match part {
      UserContentBlock::Text(text) => Some(text.text.as_ref()),
      UserContentBlock::Image(_) => None,
    })
    .collect()
}

fn route(messages: &[Message]) -> AssistantMessage {
  let last = messages
    .iter()
    .rev()
    .find(|message| !matches!(message, Message::System(_)));
  let text = match last {
    Some(Message::User(message)) => match &message.content {
      UserContent::Text(text) => text.clone(),
      UserContent::Blocks(blocks) => blocks_text(blocks),
    },
    Some(Message::Assistant(message)) => text_of(message),
    Some(Message::ToolResult(message)) => blocks_text(&message.content),
    Some(Message::System(_)) | None => String::new(),
  };
  if matches!(last, Some(Message::ToolResult(_))) {
    return answer(&format!("OK. {text}"));
  }
  if text.contains("Start a subagent") {
    return call(&[
      ("action", "spawn"),
      ("name", "reader"),
      ("message", "Summarize the plot of Moby Dick."),
    ]);
  }
  if text.contains("whale's name") {
    return call(&[
      ("action", "send"),
      ("name", "reader"),
      ("message", "What is the whale called?"),
    ]);
  }
  if text.contains("every chapter") {
    return call(&[
      ("action", "send"),
      ("name", "reader"),
      ("message", "Now go through all chapters in detail."),
    ]);
  }
  if text.contains("Stop reader") {
    return call(&[("action", "stop"), ("name", "reader")]);
  }
  if text.contains("my subagents") {
    return call(&[("action", "status")]);
  }
  if text.contains("[subagent") {
    return answer("Noted.");
  }
  if text.contains("Summarize the plot") {
    return answer("A whale, a captain, an obsession.");
  }
  if text.contains("whale called") {
    return answer("Moby Dick.");
  }
  let chapters: Vec<String> = (1..=135)
    .map(|index| format!("Chapter {index}: more whaling."))
    .collect();
  answer(&chapters.join("\n"))
}

async fn open(
  directory: &Path,
  models: &Models,
  registry: &Registry,
  model: &ModelRef,
) -> Result<(Harness, Conversation), BoxError> {
  let context = &*BACKGROUND_CONTEXT;
  let directory = directory.join("session");
  let directory = directory.to_str().ok_or("temp path is not UTF-8")?;
  let storage =
    open_native_jsonl_storage(directory, context, JsonlStorageOptions::default()).await?;
  let harness = Harness::open(
    Arc::new(storage),
    HarnessOptions::new(models.clone(), Arc::new(registry.clone())),
    context,
  )
  .await?;
  let root = harness
    .root(
      RootOptions {
        agent: Some(AgentChange {
          model: FieldChange::Set(model.clone()),
          ..AgentChange::default()
        }),
        ..RootOptions::default()
      },
      context,
    )
    .await?;
  Ok((harness, root))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Style {
  Plain,
  Color,
}

#[derive(Debug, Clone, Copy, Default)]
struct Progress {
  last_entry: Option<EntryId>,
  tool_results: usize,
}

#[derive(Clone)]
struct Ui {
  print: UnboundedSender<String>,
  style: Style,
  progress: Arc<watch::Sender<Progress>>,
}

impl Ui {
  fn color(&self, code: u8, text: &str) -> String {
    match self.style {
      Style::Color => format!("\x1b[{code}m{text}\x1b[0m"),
      Style::Plain => text.to_owned(),
    }
  }

  fn line(&self, line: String) {
    let _ = self.print.send(line);
  }

  fn parse_report(text: &str) -> Option<(&str, &str, &str)> {
    let rest = text.strip_prefix("[subagent ")?;
    let name_end = rest.find(char::is_whitespace)?;
    let (name, rest) = rest.split_at(name_end);
    if name.is_empty() {
      return None;
    }
    let rest = rest.strip_prefix(' ')?;
    let close = rest.find(']')?;
    let (status, rest) = rest.split_at(close);
    let rest = &rest[1..];
    Some((name, status, rest.strip_prefix(' ').unwrap_or(rest)))
  }

  fn event(&self, event: &AgentEvent) {
    let AgentEvent::MessageEnd { entry } = event else {
      return;
    };
    self.print_entry(entry);
    let is_tool_result = matches!(
      entry.model.as_ref().and_then(|model| model.first()),
      Some(Message::ToolResult(_))
    );
    self.progress.send_modify(|progress| {
      progress.last_entry = progress.last_entry.max(Some(entry.id));
      progress.tool_results += usize::from(is_tool_result);
    });
  }

  fn print_entry(&self, entry: &eukhe_durable::types::EntryRecord) {
    match entry.model.as_ref().and_then(|model| model.first()) {
      Some(Message::User(message)) => {
        let text = match &message.content {
          UserContent::Text(text) => text.clone(),
          UserContent::Blocks(blocks) => blocks_text(blocks),
        };
        match Self::parse_report(&text) {
          None => self.line(format!(
            "\n{} {}",
            self.color(36, &self.color(1, ">")),
            self.color(1, &text)
          )),
          Some((name, status, rest)) => {
            let shown = if rest.is_empty() { status } else { rest };
            self.line(format!(
              "\n{} {shown}",
              self.color(35, &self.color(1, &format!("> {name}:")))
            ));
          }
        }
      }
      Some(Message::Assistant(message)) => {
        for part in &message.content {
          let AssistantContentBlock::ToolCall(call) = part else {
            continue;
          };
          let field = |key: &str| call.arguments.get(key).and_then(PiJsonValue::as_str);
          let action = field("action").unwrap_or("undefined");
          let name = field("name").map_or_default(|name| format!(" {name}"));
          let quoted = field("message")
            .map_or_default(|sent| format!(" {}", serde_json::to_string(sent).unwrap_or_default()));
          self.line(self.color(33, &format!("  {} {action}{name}{quoted}", call.name)));
        }
        let text = text_of(message);
        if !text.is_empty() {
          self.line(text);
        }
      }
      Some(Message::ToolResult(message)) => {
        self.line(self.color(2, &format!("  → {}", blocks_text(&message.content))));
      }
      Some(Message::System(_)) | None => {}
    }
  }

  async fn printed(&self, entry: EntryId) {
    let _ = self
      .progress
      .subscribe()
      .wait_for(|progress| progress.last_entry >= Some(entry))
      .await;
  }

  async fn tool_results_beyond(&self, count: usize) {
    let _ = self
      .progress
      .subscribe()
      .wait_for(|progress| progress.tool_results > count)
      .await;
  }

  fn tool_results(&self) -> usize {
    self.progress.borrow().tool_results
  }

  async fn follow(&self, harness: &Harness, id: ConversationId) -> SessionResult<AgentEventStream> {
    let stream = watch_events(harness, id, &BACKGROUND_CONTEXT).await?;
    let ui = self.clone();
    stream.start(Arc::new(move |events: AgentEventBatch, _| {
      for event in events.iter() {
        ui.event(event);
      }
      futures::future::ready(Ok(())).boxed()
    }))?;
    Ok(stream)
  }
}

async fn say(root: &Conversation, text: &str) -> SessionResult<()> {
  let context = &*BACKGROUND_CONTEXT;
  root
    .submit(
      InputSubmissionDraft {
        request_id: None,
        content: UserContent::Text(text.to_owned()),
        when_busy: None,
        origin: eukhe_types::input_origin::InputOrigin::User,
        entry: None,
      },
      context,
    )
    .await?
    .wait(context)
    .await?;
  Ok(())
}

async fn settle(harness: &Harness, root: &Conversation, ui: &Ui) -> SessionResult<()> {
  let context = &*BACKGROUND_CONTEXT;
  let reporters = subagents_of(harness, root.id(), context).await?.reporters;
  for id in reporters.into_values() {
    harness.wait_for_task(id, context).await?;
  }
  root.wait_for_idle(context).await?;
  let newest = root
    .entries(ConversationEntryQuery::default(), 20, None, context)
    .await?
    .items
    .into_iter()
    .find(|entry| entry.model.as_ref().is_some_and(|model| !model.is_empty()));
  if let Some(entry) = newest {
    ui.printed(entry.id).await;
  }
  Ok(())
}

async fn until<F, Fut>(mut check: F) -> SessionResult<()>
where
  F: FnMut() -> Fut,
  Fut: Future<Output = SessionResult<bool>>,
{
  for _ in 0..1000 {
    if check().await? {
      break;
    }
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
  Ok(())
}

async fn working(harness: &Harness, root: &Conversation, name: &str) -> SessionResult<bool> {
  let context = &*BACKGROUND_CONTEXT;
  let Some(agent) = subagents_of(harness, root.id(), context)
    .await?
    .agents
    .get(name)
    .cloned()
  else {
    return Ok(false);
  };
  Ok(
    harness
      .snapshot(&LIVE_DOC, agent.conversation_id, context)
      .await?
      .is_some_and(|live| live.get("run").is_some()),
  )
}

async fn reporter_count(harness: &Harness, root: &Conversation) -> SessionResult<usize> {
  Ok(
    subagents_of(harness, root.id(), &BACKGROUND_CONTEXT)
      .await?
      .reporters
      .len(),
  )
}

async fn background(ui: Ui, openai: bool) -> Result<(), BoxError> {
  let context = &*BACKGROUND_CONTEXT;
  let models = create_models(CreateModelsOptions::default());
  let mut model = ModelRef {
    provider: "openai".to_owned(),
    model_id: "gpt-6-sol".to_owned(),
  };
  if openai {
    models.set_provider(openai_provider());
  } else {
    let faux = faux_provider(RegisterFauxProviderOptions {
      tokens_per_second: Some(50.0),
      ..RegisterFauxProviderOptions::default()
    });
    models.set_provider(faux.provider.clone());
    model = ModelRef {
      provider: "faux".to_owned(),
      model_id: "faux-1".to_owned(),
    };
    let step = FauxResponseStep::factory(|request, _, _, _| Ok(route(request.messages())));
    faux.set_responses(vec![step; 40]);
  }
  let registry = create_registry();
  registry.install(Arc::clone(&SUBAGENT_TOOLS))?;
  let directory = tempfile::Builder::new()
    .prefix("pi-durable-subagents-")
    .tempdir()?;

  let (mut harness, mut root) = open(directory.path(), &models, &registry, &model).await?;
  let mut streams = vec![ui.follow(&harness, root.id()).await?];

  say(
    &root,
    "Start a subagent named reader that summarizes Moby Dick.",
  )
  .await?;
  settle(&harness, &root, &ui).await?;

  say(&root, "Ask reader to summarize every chapter.").await?;
  until(|| working(&harness, &root, "reader")).await?;
  say(&root, "Stop reader.").await?;
  settle(&harness, &root, &ui).await?;

  say(&root, "What are my subagents doing?").await?;
  settle(&harness, &root, &ui).await?;

  let before = reporter_count(&harness, &root).await?;
  let shown = ui.tool_results();
  root
    .submit(
      InputSubmissionDraft {
        request_id: None,
        content: UserContent::Text("Ask reader for the whale's name.".to_owned()),
        when_busy: None,
        origin: eukhe_types::input_origin::InputOrigin::User,
        entry: None,
      },
      context,
    )
    .await?;
  until(|| async { Ok(reporter_count(&harness, &root).await? > before) }).await?;
  ui.tool_results_beyond(shown).await;
  harness.close(context).await?;
  ui.line(ui.color(2, "\n  (process restarts)"));
  (harness, root) = open(directory.path(), &models, &registry, &model).await?;
  streams.push(ui.follow(&harness, root.id()).await?);
  settle(&harness, &root, &ui).await?;

  harness.close(context).await?;
  drop(streams);
  directory.close()?;
  Ok(())
}
