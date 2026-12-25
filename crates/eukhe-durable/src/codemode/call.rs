use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use eukhe_ai::utils::context_tokens::model_tokenizer;
use eukhe_chord::context::{AbortReason, AbortSignal, Context};
use eukhe_chord::delta::DraftItem;
use eukhe_chord::json::{from_json, to_json, utf16_prefix, JsonValue};
use eukhe_tokens::Tokenizer;
use eukhe_types::pi_ai::{JsonObject as PiJsonObject, TextContent, UserContentBlock};
use futures::future::BoxFuture;
use futures::stream::FuturesUnordered;
use futures::{FutureExt, StreamExt};
use tokio::sync::{OnceCell, Semaphore};

use super::discover::discover;
use super::docs::{
  CodemodeJournal, CodemodeRunState, CodemodeStart, CodemodeStore, JournalEntry, JournalGlobal,
  StartNamespace, StartTool, CODEMODE_JOURNAL_DOC, CODEMODE_RUN_DOC, CODEMODE_STORE_DOC,
};
use super::identifier::to_codemode_identifier;
use super::models::{
  catalog_call, model_call_tool, CATALOG_GLOBALS, CODEMODE_INTERNAL_PREFIX, GENERATE_IMAGES_TOOL,
  MAX_CONCURRENT_MODEL_CALLS, MODEL_CALL_GLOBALS,
};
use super::output::{
  format_result, FormatOptions, OutputFiles, OutputWriteError, DEFAULT_MAX_OUTPUT_TOKENS,
};
use super::sandbox::{CodemodeRun, CodemodeRunEvent, CodemodeRunHandle, CodemodeRunOptions};
use super::source::parse_codemode_source;
use super::tool::{CodemodeToolOptions, CODEMODE_MODULE_VERSION, OUTPUT_LIMITS};
use super::types::{
  CodemodeCallStatus, CodemodeCallTarget, CodemodeDeclaredGlobal, CodemodeDeclaredTool,
  CodemodeEnding, CodemodeErrorKind, CodemodeHostCall, CodemodeNestedCall, CodemodeOutcome,
  CodemodeResult, CodemodeToolDetails,
};
use super::{describe, CodemodeModels};
use crate::env::ExecutionEnv;
use crate::harness::tool::{nested_call_task, ToolTaskInput};
use crate::harness::types::{
  ExecuteToolOptions, NestedToolExecutionResult, ToolDiagnosticSeverity, ToolExecutionApi,
  ToolExecutionApiExt, ToolExecutionResult,
};
use crate::session::{SessionError, SessionResult};

const ARGS_PREVIEW_CHARS: usize = 200;
const ERROR_PREVIEW_CHARS: usize = 500;

pub(super) const DISCOVERY_GLOBALS: [&str; 3] =
  ["searchTools", "describeTool", "describeNamespace"];

fn is_internal_tool(name: &str) -> bool {
  name.starts_with(CODEMODE_INTERNAL_PREFIX)
}

fn script_tool_name(name: &str) -> &str {
  name.strip_prefix(CODEMODE_INTERNAL_PREFIX).unwrap_or(name)
}

fn cut(text: &str, max: usize) -> String {
  if text.encode_utf16().nth(max).is_none() {
    return text.to_owned();
  }
  format!("{}...", utf16_prefix(text, max - 3))
}

fn error_result(message: String) -> ToolExecutionResult {
  ToolExecutionResult {
    output: Some(vec![UserContentBlock::Text(TextContent::new(message))]),
    is_error: Some(true),
    ..ToolExecutionResult::default()
  }
}

fn divergence(message: &str) -> ToolExecutionResult {
  error_result(format!(
    "The script took a different path when resumed after a restart: {message}"
  ))
}

fn now_ms() -> f64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0.0, |elapsed| elapsed.as_secs_f64() * 1000.0)
    .floor()
}

fn abort_reason(cx: &Context) -> Option<AbortReason> {
  cx.abort_signal()
    .and_then(|signal: AbortSignal| signal.reason())
}

fn json_text(value: Option<&JsonValue>) -> String {
  value.map_or_default(ToString::to_string)
}

fn call_key(id: u64) -> String {
  format!("c{id}")
}

fn result_index(seq: u64) -> usize {
  usize::try_from(seq).unwrap_or(usize::MAX)
}

fn describe_call_of(target: CodemodeCallTarget, name: &str, args: Option<&JsonValue>) -> String {
  let prefix = match target {
    CodemodeCallTarget::Tool => "tools.",
    CodemodeCallTarget::Global => "",
  };
  format!("{prefix}{name}({})", json_text(args))
}

fn describe_call(call: &CodemodeHostCall) -> String {
  describe_call_of(call.target, &call.name, call.args.as_ref())
}

fn text_of(value: Option<&JsonValue>) -> String {
  if let Some(JsonValue::String(text)) = value {
    return text.to_string();
  }
  if let Some(JsonValue::Array(items)) = value {
    return items
      .iter()
      .filter(|item| item.get("type").and_then(JsonValue::as_str) == Some("text"))
      .filter_map(|item| item.get("text").and_then(JsonValue::as_str))
      .collect::<Vec<_>>()
      .join("\n");
  }
  String::new()
}

fn outcome_of(name: &str, structured: bool, result: &NestedToolExecutionResult) -> CodemodeOutcome {
  let value = if structured {
    result.structured_output.clone()
  } else {
    Some(JsonValue::from(text_of(result.structured_output.as_ref())))
  };
  if !result.is_error || (structured && value.is_some()) {
    return CodemodeOutcome::Ok { value };
  }
  let message = value
    .as_ref()
    .and_then(JsonValue::as_str)
    .filter(|text| !text.is_empty())
    .map_or_else(|| error_diagnostics(result), str::to_owned);
  let message = if message.is_empty() {
    format!("Tool {name} failed")
  } else {
    message
  };
  CodemodeOutcome::Err {
    message,
    properties: value.map(|value| std::iter::once(("structuredOutput", value)).collect()),
  }
}

fn error_diagnostics(result: &NestedToolExecutionResult) -> String {
  result
    .diagnostics
    .iter()
    .filter(|diagnostic| diagnostic.severity == ToolDiagnosticSeverity::Error)
    .map(|diagnostic| diagnostic.message.as_str())
    .collect::<Vec<_>>()
    .join("\n")
}

fn count_images(value: Option<&JsonValue>) -> u64 {
  value
    .and_then(|value| value.get("output"))
    .and_then(JsonValue::as_array)
    .map_or(0, |items| {
      items
        .iter()
        .filter(|item| item.get("type").and_then(JsonValue::as_str) == Some("image"))
        .count() as u64
    })
}

fn as_tool_call(call: CodemodeHostCall) -> CodemodeHostCall {
  if call.target == CodemodeCallTarget::Tool {
    return call;
  }
  let Some(tool) = model_call_tool(&call.name) else {
    return call;
  };
  let argument = |index: usize| {
    call
      .args
      .as_ref()
      .and_then(|args| args.get_index(index))
      .cloned()
      .unwrap_or(JsonValue::Null)
  };
  let args: eukhe_chord::json::JsonObject = [("model", argument(0)), ("context", argument(1))]
    .into_iter()
    .collect();
  CodemodeHostCall {
    id: call.id,
    target: CodemodeCallTarget::Tool,
    name: tool.to_owned(),
    args: Some(JsonValue::Object(Arc::new(args))),
  }
}

struct CallDone {
  outcome: CodemodeOutcome,
  result: Option<NestedToolExecutionResult>,
}

impl CallDone {
  fn rejected(message: String) -> Self {
    Self {
      outcome: CodemodeOutcome::Err {
        message,
        properties: None,
      },
      result: None,
    }
  }

  fn resolved(value: Option<JsonValue>) -> Self {
    Self {
      outcome: CodemodeOutcome::Ok { value },
      result: None,
    }
  }
}

struct Finished {
  id: u64,
  at: f64,
  outcome: CodemodeOutcome,
  global: Option<JournalGlobal>,
}

struct CallCompletion {
  call: CodemodeHostCall,
  at: Option<f64>,
  done: SessionResult<CallDone>,
}

struct Work {
  result: SessionResult<()>,
  action: WorkAction,
}

enum WorkAction {
  Fingerprint,
  Decided {
    abort: String,
  },
  Released {
    calls: Vec<CodemodeHostCall>,
    other: Option<(usize, String)>,
  },
  Pumped {
    batch: Vec<Finished>,
    issued: u64,
  },
}

enum Gated {
  DeliverReplayed,
  CallReplayed(CodemodeHostCall),
  Release,
}

enum Found {
  Done(ToolExecutionResult),
  Start {
    start: CodemodeStart,
    journal: CodemodeJournal,
    rerun: bool,
  },
}

#[expect(
  clippy::too_many_lines,
  reason = "one ported upstream routine: build the start record, then find or commit it"
)]
pub(super) async fn execute(
  options: Arc<CodemodeToolOptions>,
  api: Arc<dyn ToolExecutionApi>,
  cx: Context,
  source: &str,
) -> SessionResult<ToolExecutionResult> {
  let parsed = parse_codemode_source(source).map_err(|error| SessionError::error(error.0))?;
  let agent = api.agent(&cx).await?;
  let tokenizer = agent
    .model
    .as_ref()
    .and_then(|model| api.models().get_model(&model.provider, &model.model_id))
    .map_or_else(Tokenizer::unknown_model, |model| model_tokenizer(&model));
  let tools: Vec<StartTool> = agent
    .callable
    .iter()
    .map(|tool| StartTool {
      name: tool.name.clone(),
      js_name: to_codemode_identifier(&tool.name),
      description: describe::sample_of(tool),
      structured: tool.structured_output_schema.is_some(),
      hidden: is_internal_tool(&tool.name),
    })
    .collect();
  let mut namespaces: Vec<StartNamespace> = Vec::new();
  for tool in tools.iter().filter(|tool| !tool.hidden) {
    let Some(namespace) = describe::namespace_of(&tool.name, &options.namespaces) else {
      continue;
    };
    if let Some(entry) = namespaces
      .iter_mut()
      .find(|entry| entry.name == namespace.name)
    {
      entry.tools.push(tool.name.clone());
    } else {
      namespaces.push(StartNamespace {
        name: namespace.name.clone(),
        description: namespace.description.clone(),
        instructions: namespace.instructions.clone(),
        tools: vec![tool.name.clone()],
      });
    }
  }
  let models = match options.models {
    CodemodeModels::Included => Some(CATALOG_GLOBALS.iter().chain(&MODEL_CALL_GLOBALS)),
    CodemodeModels::Excluded => None,
  };
  let globals: Vec<CodemodeDeclaredGlobal> = DISCOVERY_GLOBALS
    .iter()
    .chain(models.into_iter().flatten())
    .map(|name| CodemodeDeclaredGlobal {
      name: (*name).to_owned(),
      spread: true,
    })
    .chain(options.globals.iter().map(|global| CodemodeDeclaredGlobal {
      name: global.name.clone(),
      spread: global.spread,
    }))
    .collect();
  let now = now_ms();
  #[expect(
    clippy::cast_possible_truncation,
    reason = "the seed is the low 32 random bits of a v4 UUID"
  )]
  let seed = uuid::Uuid::new_v4().as_u128() as u32;
  let task_id = api.task_id();
  let conversation_id = api.conversation_id();
  let max_output_tokens = parsed
    .options
    .max_output_tokens
    .unwrap_or(DEFAULT_MAX_OUTPUT_TOKENS);
  #[expect(clippy::cast_precision_loss, reason = "timeouts are at most 2^31 ms")]
  let deadline = parsed
    .options
    .timeout_ms
    .map(|timeout| now + timeout as f64);
  let found = api
    .commit(
      move |tx| async move {
        let run = tx.doc(&CODEMODE_RUN_DOC, task_id).await?;
        let state: CodemodeRunState = from_json(&run.value()?)?;
        if let Some(result) = state.result {
          return Ok(Found::Done(result));
        }
        let rerun = state.start.is_some();
        let start = if let Some(start) = state.start {
          start
        } else {
          let store = tx.doc(&CODEMODE_STORE_DOC, conversation_id).await?;
          let store: CodemodeStore = from_json(&store.value()?)?;
          let start = CodemodeStart {
            version: CODEMODE_MODULE_VERSION,
            started_at: now,
            seed,
            fingerprint: None,
            deadline,
            tools,
            namespaces,
            globals,
            max_output_tokens,
            store: store.values,
          };
          run.set("start", to_json(&start)?)?;
          start
        };
        let journal = tx.doc(&CODEMODE_JOURNAL_DOC, task_id).await?;
        let journal: CodemodeJournal = from_json(&journal.value()?)?;
        Ok(Found::Start {
          start,
          journal,
          rerun,
        })
      },
      &cx,
    )
    .await?;
  let (start, journal, rerun) = match found {
    Found::Done(result) => return Ok(result),
    Found::Start {
      start,
      journal,
      rerun,
    } => (start, journal, rerun),
  };
  let attempt = if rerun {
    Attempt::Rerun
  } else {
    Attempt::First
  };
  let call = CodemodeCall::new(options, api, cx, tokenizer, start, journal, attempt);
  call.execute(&parsed.code).await
}

/// Whether this call is the first attempt or a rerun of an earlier one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Attempt {
  First,
  Rerun,
}

/// Whether this call aborted the run's VM.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RunAbort {
  NotAborted,
  Aborted,
}

/// Whether a journal commit of finished calls and counts is in flight.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PumpCommit {
  Idle,
  InFlight,
}

/// Which terminal phase the call is in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Terminal {
  No,
  Ended,
  Failed,
}

/// The replay position and results waiting to be delivered.
struct Replay {
  /// Replayed entries delivered so far.
  next_replayed: usize,
  /// Results of journaled calls, ready to deliver in journal order.
  ready: HashMap<u64, CodemodeOutcome>,
}

impl Replay {
  fn new() -> Self {
    Self {
      next_replayed: 0,
      ready: HashMap::new(),
    }
  }
}

/// What a replayed call does with the journal.
enum ReplayAction {
  Gate(Gated),
  Diverge(String),
}

/// The script call's lifecycle.
enum CallPhase {
  /// The fingerprint gate is not open: actions wait in `pending`, calls
  /// wait in `held`, and `replay` carries the journal progress.
  Gated {
    pending: Vec<Gated>,
    replay: Replay,
    held: Vec<CodemodeHostCall>,
  },
  /// The gate is open and the journal is replayed in order.
  Replaying {
    replay: Replay,
    held: Vec<CodemodeHostCall>,
  },
  /// The gate is open and the journal is delivered; held calls wait for
  /// their earlier-attempt keys to be checked before live calls launch.
  Releasing { held: Vec<CodemodeHostCall> },
  /// Live calls may launch once their issued count is committed.
  Live { waiting: Vec<CodemodeHostCall> },
  /// The call decided its outcome (divergence, mismatch, fingerprint).
  Ended { result: ToolExecutionResult },
  /// The call failed.
  Failed { error: SessionError },
}

impl CallPhase {
  /// The initial phase: the fingerprint gate is closed.
  fn gated() -> Self {
    Self::Gated {
      pending: Vec::new(),
      replay: Replay::new(),
      held: Vec::new(),
    }
  }

  fn terminal(&self) -> Terminal {
    match self {
      Self::Ended { .. } => Terminal::Ended,
      Self::Failed { .. } => Terminal::Failed,
      Self::Gated { .. } | Self::Replaying { .. } | Self::Releasing { .. } | Self::Live { .. } => {
        Terminal::No
      }
    }
  }
}

/// The state of one execution.
struct CodemodeCall {
  options: Arc<CodemodeToolOptions>,
  api: Arc<dyn ToolExecutionApi>,
  cx: Context,
  tokenizer: Arc<Tokenizer>,
  start: Arc<CodemodeStart>,
  replayed: Vec<JournalEntry>,
  replay_index: HashMap<u64, usize>,
  journal_length: u64,
  /// Whether an earlier attempt ran this call: its nested call keys may
  /// already exist.
  attempt: Attempt,
  /// The count an earlier attempt recorded after the script's first run.
  first_issued: Option<u64>,
  durable_issued: u64,
  /// Live: finished calls waiting for their journal commit.
  queue: Vec<Finished>,
  acks: BTreeMap<u64, u64>,
  pump_commit: PumpCommit,
  /// Whether this call aborted the run (TS `controller.signal.aborted`).
  aborted: RunAbort,
  /// Set with a terminal phase and when the run finishes: what work in
  /// flight checks before a paid model call.
  stopped_flag: Arc<AtomicBool>,
  model_slots: Arc<Semaphore>,
  generated_images: u64,
  rows: BTreeMap<u64, CodemodeNestedCall>,
  phase: CallPhase,
  run: Option<CodemodeRunHandle>,
  commits: FuturesUnordered<BoxFuture<'static, Work>>,
  calls: FuturesUnordered<BoxFuture<'static, CallCompletion>>,
}

impl CodemodeCall {
  fn new(
    options: Arc<CodemodeToolOptions>,
    api: Arc<dyn ToolExecutionApi>,
    cx: Context,
    tokenizer: Arc<Tokenizer>,
    start: CodemodeStart,
    journal: CodemodeJournal,
    attempt: Attempt,
  ) -> Self {
    let replay_index = journal
      .entries
      .iter()
      .enumerate()
      .map(|(index, entry)| (entry.id, index))
      .collect();
    let durable_issued = journal
      .entries
      .iter()
      .filter_map(|entry| entry.issued_after)
      .fold(journal.first_issued.unwrap_or(0), u64::max);
    Self {
      options,
      api,
      cx,
      tokenizer,
      start: Arc::new(start),
      replay_index,
      journal_length: journal.entries.len() as u64,
      attempt,
      first_issued: journal.first_issued,
      durable_issued,
      replayed: journal.entries,
      queue: Vec::new(),
      acks: BTreeMap::new(),
      pump_commit: PumpCommit::Idle,
      aborted: RunAbort::NotAborted,
      stopped_flag: Arc::new(AtomicBool::new(false)),
      model_slots: Arc::new(Semaphore::new(MAX_CONCURRENT_MODEL_CALLS)),
      generated_images: 0,
      rows: BTreeMap::new(),
      phase: CallPhase::gated(),
      run: None,
      commits: FuturesUnordered::new(),
      calls: FuturesUnordered::new(),
    }
  }

  fn run(&self) -> &CodemodeRunHandle {
    self.run.as_ref().expect("the run started")
  }

  fn take_phase(&mut self) -> CallPhase {
    std::mem::replace(&mut self.phase, CallPhase::gated())
  }

  fn started_row(&mut self, call: &CodemodeHostCall) {
    self
      .rows
      .entry(call.id)
      .or_insert_with(|| CodemodeNestedCall {
        id: call.id,
        name: script_tool_name(&call.name).to_owned(),
        args: cut(&json_text(call.args.as_ref()), ARGS_PREVIEW_CHARS),
        status: CodemodeCallStatus::Running,
        duration_ms: None,
        error: None,
      });
  }

  fn with_details(&self, result: ToolExecutionResult) -> ToolExecutionResult {
    ToolExecutionResult {
      details: Some(to_json(&details_of(&self.rows)).unwrap_or_else(|_| JsonValue::object())),
      ..result
    }
  }

  fn replay_action(
    &self,
    call: &CodemodeHostCall,
    index: usize,
    replay: &mut Replay,
  ) -> ReplayAction {
    let Some(global) = self
      .replayed
      .get(index)
      .and_then(|entry| entry.global.as_ref())
    else {
      if call.target != CodemodeCallTarget::Tool {
        return ReplayAction::Diverge(format!(
          "call {} is {}, but was a tool call",
          call.id,
          describe_call(call)
        ));
      }
      return ReplayAction::Gate(Gated::CallReplayed(call.clone()));
    };
    if call.target != CodemodeCallTarget::Global
      || call.name != global.name
      || call.args != global.args
    {
      return ReplayAction::Diverge(format!(
        "call {} is {}, but was a call to {}",
        call.id,
        describe_call(call),
        global.name
      ));
    }
    replay.ready.insert(call.id, global.outcome.clone());
    ReplayAction::Gate(Gated::DeliverReplayed)
  }
  async fn execute(mut self, code: &str) -> SessionResult<ToolExecutionResult> {
    if self.start.version != CODEMODE_MODULE_VERSION {
      let message = format!(
                "The script cannot resume: it started under code mode version {}, this is {CODEMODE_MODULE_VERSION}.",
                self.start.version
            );
      return self.decide(error_result(message)).await;
    }
    let remaining = self.start.deadline.map(|deadline| deadline - now_ms());
    if remaining.is_some_and(|remaining| remaining <= 0.0) {
      return self
        .decide(error_result(
          "Script timed out: its deadline passed while it was interrupted.".to_owned(),
        ))
        .await;
    }
    let options = CodemodeRunOptions {
      started_at: self.start.started_at,
      seed: self.start.seed,
      tools: self
        .start
        .tools
        .iter()
        .filter(|tool| !tool.hidden)
        .map(|tool| CodemodeDeclaredTool {
          name: tool.name.clone(),
          js_name: tool.js_name.clone(),
          description: tool.description.clone(),
        })
        .collect(),
      globals: self.start.globals.clone(),
      store: self.start.store.as_object().map_or_default(|values| {
        values
          .iter()
          .map(|(key, value)| (key.to_string(), value.clone()))
          .collect()
      }),
      timeout_ms: remaining,
    };
    let mut run = self
      .options
      .sandbox
      .start(code, options)
      .map_err(|error| SessionError::error(error.to_string()))?;
    self.run = Some(run.handle());
    let (call, result) = self.drive(&mut run).await;
    self = call;
    self.stopped_flag.store(true, Ordering::SeqCst);
    self.calls = FuturesUnordered::new();
    while let Some(work) = self.commits.next().await {
      if let (WorkAction::Decided { .. }, Err(error)) = (work.action, work.result) {
        self = self.fail(error);
      }
    }
    let Some(result) = result else {
      return Err(SessionError::error(
        "The code mode sandbox ended without a result",
      ));
    };
    self.finish(result).await
  }

  /// Process the run's events and the call's work until the run finishes.
  async fn drive(mut self, run: &mut CodemodeRun) -> (Self, Option<CodemodeResult>) {
    enum Driving {
      Event(Option<CodemodeRunEvent>),
      Work(Work),
      CallDone(Box<CallCompletion>),
      Abort(String),
    }
    let mut abort = self
      .cx
      .abort_signal()
      .map(|signal| async move { signal.cancelled().await }.boxed());
    loop {
      let step = tokio::select! {
          event = run.next_event() => Driving::Event(event),
          Some(work) = self.commits.next() => Driving::Work(work),
          Some(completion) = self.calls.next() => Driving::CallDone(Box::new(completion)),
          reason = async { abort.as_mut().expect("guarded").await }, if abort.is_some() => {
              Driving::Abort(reason.to_string())
          }
      };
      match step {
        Driving::Event(Some(CodemodeRunEvent::Started { fingerprint })) => {
          self = self.on_started(fingerprint);
        }
        Driving::Event(Some(CodemodeRunEvent::Call(call))) => {
          self = self.on_call(call);
        }
        Driving::Event(Some(CodemodeRunEvent::Idle { seq, issued })) => {
          self = self.on_idle(seq, issued);
        }
        Driving::Event(Some(CodemodeRunEvent::Finished(result))) => {
          return (self, Some(result));
        }
        Driving::Event(None) => return (self, None),
        Driving::Work(work) => self = self.on_work(work),
        Driving::CallDone(completion) => self = self.finish_call(*completion),
        Driving::Abort(reason) => {
          abort = None;
          self = self.abort_run(reason);
        }
      }
    }
  }

  fn abort_run(mut self, message: String) -> Self {
    self.aborted = RunAbort::Aborted;
    self.stopped_flag.store(true, Ordering::SeqCst);
    if let Some(run) = &self.run {
      run.abort(message);
    }
    self
  }

  fn fail(mut self, error: SessionError) -> Self {
    match self.phase.terminal() {
      Terminal::Failed => self,
      Terminal::Ended => self.abort_run(error.to_string()),
      Terminal::No => {
        let message = error.to_string();
        self.phase = CallPhase::Failed { error };
        self.abort_run(message)
      }
    }
  }

  /// End the call with `message`: store it as the outcome, then stop the
  /// VM with an error the script cannot catch.
  fn diverge(self, message: &str) -> Self {
    match self.phase.terminal() {
      Terminal::Ended | Terminal::Failed => self,
      Terminal::No => {
        let result = self.with_details(divergence(message));
        self.end(result, message.to_owned())
      }
    }
  }

  /// Decide `result` as the outcome: store it, then stop the VM with
  /// `abort`.
  fn end(mut self, result: ToolExecutionResult, abort: String) -> Self {
    match self.phase.terminal() {
      Terminal::Ended | Terminal::Failed => self,
      Terminal::No => {
        self.stopped_flag.store(true, Ordering::SeqCst);
        let stored = store_decided(&self.api, &self.cx, result.clone());
        self.commits.push(
          async move {
            Work {
              result: stored.await,
              action: WorkAction::Decided { abort },
            }
          }
          .boxed(),
        );
        self.phase = CallPhase::Ended { result };
        self
      }
    }
  }

  /// Store an outcome the call decided before or without a VM; returns it.
  async fn decide(self, decided: ToolExecutionResult) -> SessionResult<ToolExecutionResult> {
    decide_outcome(&self.api, &self.cx, &self.rows, decided).await
  }

  fn on_work(self, work: Work) -> Self {
    if let Err(error) = work.result {
      return self.fail(error);
    }
    match work.action {
      WorkAction::Fingerprint => self.open_gate(),
      WorkAction::Decided { abort } => match self.aborted {
        RunAbort::NotAborted => self.abort_run(abort),
        RunAbort::Aborted => self,
      },
      WorkAction::Released { calls, other } => self.apply_release(calls, other),
      WorkAction::Pumped { batch, issued } => self.apply_pumped(batch, issued),
    }
  }

  /// Apply a held-calls check: a call another attempt made under a key
  /// diverges; none found releases the held calls.
  fn apply_release(self, calls: Vec<CodemodeHostCall>, other: Option<(usize, String)>) -> Self {
    match self.phase.terminal() {
      Terminal::Ended | Terminal::Failed => return self,
      Terminal::No => {}
    }
    if self.run.as_ref().is_some_and(CodemodeRunHandle::finished) {
      return self;
    }
    let Some((index, other)) = other else {
      return self.finish_release(calls);
    };
    let Some(call) = calls.get(index) else {
      return self;
    };
    self.diverge(&format!(
      "call {} is {}, but was {other}",
      call.id,
      describe_call(call)
    ))
  }

  /// Apply a journal commit: count its calls, deliver its results, and
  /// launch what the counts cover.
  fn apply_pumped(mut self, batch: Vec<Finished>, issued: u64) -> Self {
    self.durable_issued = self.durable_issued.max(issued);
    for item in batch {
      self.journal_length += 1;
      if let Err(error) = self
        .run()
        .deliver(self.journal_length, item.at, item.id, &item.outcome)
      {
        let error = SessionError::error(error.to_string());
        return self.fail(error);
      }
    }
    self = self.launch_covered();
    self.pump_commit = PumpCommit::Idle;
    self.pump()
  }

  fn finish_call(mut self, completion: CallCompletion) -> Self {
    let CallCompletion { call, at, done } = completion;
    let done = match done {
      Ok(done) => done,
      Err(error) => return self.call_failed(&call, error),
    };
    let global = match call.target {
      CodemodeCallTarget::Tool => {
        self.finish_tool(call.id, &done);
        None
      }
      CodemodeCallTarget::Global => Some(JournalGlobal {
        name: call.name,
        args: call.args,
        outcome: done.outcome.clone(),
      }),
    };
    match at {
      Some(at) => {
        self.queue.push(Finished {
          id: call.id,
          at,
          outcome: done.outcome,
          global,
        });
        self.pump()
      }
      None => match self.take_phase() {
        CallPhase::Replaying { mut replay, held } => {
          replay.ready.insert(call.id, done.outcome);
          self.phase = CallPhase::Replaying { replay, held };
          self.deliver_replayed()
        }
        CallPhase::Gated {
          pending,
          replay,
          held,
        } => {
          self.phase = CallPhase::Gated {
            pending,
            replay,
            held,
          };
          self
        }
        CallPhase::Releasing { held } => {
          self.phase = CallPhase::Releasing { held };
          self
        }
        CallPhase::Live { waiting } => {
          self.phase = CallPhase::Live { waiting };
          self
        }
        CallPhase::Ended { result } => {
          self.phase = CallPhase::Ended { result };
          self
        }
        CallPhase::Failed { error } => {
          self.phase = CallPhase::Failed { error };
          self
        }
      },
    }
  }

  /// A call's work failed: an abort fails the call; anything else is a key
  /// an earlier attempt admitted with another tool or other arguments.
  fn call_failed(self, call: &CodemodeHostCall, error: SessionError) -> Self {
    match self.phase.terminal() {
      Terminal::Ended | Terminal::Failed => return self,
      Terminal::No => {}
    }
    if self.run.as_ref().is_some_and(CodemodeRunHandle::finished) {
      return self;
    }
    if self.cx.aborted() {
      self.fail(error)
    } else {
      self.diverge(&format!(
        "call {} is {}: {error}",
        call.id,
        describe_call(call)
      ))
    }
  }

  fn on_started(self, fingerprint: String) -> Self {
    let Some(recorded) = self.start.fingerprint.clone() else {
      let task_id = self.api.task_id();
      let committed = self.api.commit(
        move |tx| async move {
          let run = tx.doc(&CODEMODE_RUN_DOC, task_id).await?;
          if let Some(start) = run.get("start")? {
            if let Some(start) = start.as_draft() {
              start.set("fingerprint", fingerprint)?;
            }
          }
          Ok(())
        },
        &self.cx,
      );
      self.commits.push(
        async move {
          Work {
            result: committed.await,
            action: WorkAction::Fingerprint,
          }
        }
        .boxed(),
      );
      return self;
    };
    if self
      .options
      .sandbox
      .accepts_fingerprint(&recorded, &fingerprint)
    {
      self.open_gate()
    } else {
      let result = self.with_details(error_result(format!(
        "The script cannot resume: the sandbox changed since it started ({recorded} -> {fingerprint})."
      )));
      self.end(result, "Sandbox fingerprint changed".to_owned())
    }
  }

  fn open_gate(self) -> Self {
    let mut call = self;
    match call.take_phase() {
      CallPhase::Gated {
        pending,
        replay,
        held,
      } => {
        if call.replayed.is_empty() {
          call.phase = CallPhase::Releasing { held };
          if call.attempt == Attempt::First {
            call = call.release();
          }
        } else {
          call.phase = CallPhase::Replaying { replay, held };
          call = call.deliver_replayed();
        }
        for action in pending {
          call = call.perform(action);
        }
        call
      }
      CallPhase::Replaying { replay, held } => {
        call.phase = CallPhase::Replaying { replay, held };
        call
      }
      CallPhase::Releasing { held } => {
        call.phase = CallPhase::Releasing { held };
        call
      }
      CallPhase::Live { waiting } => {
        call.phase = CallPhase::Live { waiting };
        call
      }
      CallPhase::Ended { result } => {
        call.phase = CallPhase::Ended { result };
        call
      }
      CallPhase::Failed { error } => {
        call.phase = CallPhase::Failed { error };
        call
      }
    }
  }

  fn gate(self, action: Gated) -> Self {
    let mut call = self;
    match call.take_phase() {
      CallPhase::Gated {
        mut pending,
        replay,
        held,
      } => {
        pending.push(action);
        call.phase = CallPhase::Gated {
          pending,
          replay,
          held,
        };
        call
      }
      phase @ (CallPhase::Replaying { .. }
      | CallPhase::Releasing { .. }
      | CallPhase::Live { .. }) => {
        call.phase = phase;
        call.perform(action)
      }
      phase @ (CallPhase::Ended { .. } | CallPhase::Failed { .. }) => {
        call.phase = phase;
        call
      }
    }
  }

  fn perform(self, action: Gated) -> Self {
    match action {
      Gated::DeliverReplayed => self.deliver_replayed(),
      Gated::Release => self.release(),
      Gated::CallReplayed(call) => {
        let state = self;
        let running = state.call_tool(&call);
        state.calls.push(
          async move {
            CallCompletion {
              call,
              at: None,
              done: running.await,
            }
          }
          .boxed(),
        );
        state
      }
    }
  }

  fn on_call(self, made: CodemodeHostCall) -> Self {
    match self.phase.terminal() {
      Terminal::Ended | Terminal::Failed => return self,
      Terminal::No => {}
    }
    if self.run.as_ref().is_some_and(CodemodeRunHandle::finished) {
      return self;
    }
    let mut call = self;
    let made = as_tool_call(made);
    if made.target == CodemodeCallTarget::Tool {
      call.started_row(&made);
    }
    match call.take_phase() {
      CallPhase::Gated {
        pending,
        mut replay,
        mut held,
      } => {
        let index = if call.replayed.is_empty() {
          None
        } else {
          call.replay_index.get(&made.id).copied()
        };
        let Some(index) = index else {
          held.push(made);
          call.phase = CallPhase::Gated {
            pending,
            replay,
            held,
          };
          return call;
        };
        match call.replay_action(&made, index, &mut replay) {
          ReplayAction::Gate(action) => {
            call.phase = CallPhase::Gated {
              pending,
              replay,
              held,
            };
            call.gate(action)
          }
          ReplayAction::Diverge(message) => {
            call.phase = CallPhase::Gated {
              pending,
              replay,
              held,
            };
            call.diverge(&message)
          }
        }
      }
      CallPhase::Replaying {
        mut replay,
        mut held,
      } => {
        let Some(index) = call.replay_index.get(&made.id).copied() else {
          held.push(made);
          call.phase = CallPhase::Replaying { replay, held };
          return call;
        };
        match call.replay_action(&made, index, &mut replay) {
          ReplayAction::Gate(action) => {
            call.phase = CallPhase::Replaying { replay, held };
            call.gate(action)
          }
          ReplayAction::Diverge(message) => {
            call.phase = CallPhase::Replaying { replay, held };
            call.diverge(&message)
          }
        }
      }
      CallPhase::Releasing { mut held } => {
        held.push(made);
        call.phase = CallPhase::Releasing { held };
        call
      }
      CallPhase::Live { mut waiting } => {
        waiting.push(made);
        call.phase = CallPhase::Live { waiting };
        call.launch_covered()
      }
      phase @ (CallPhase::Ended { .. } | CallPhase::Failed { .. }) => {
        call.phase = phase;
        call
      }
    }
  }

  /// Replay: deliver journaled results in journal order, each once the VM
  /// has issued its call.
  fn deliver_replayed(self) -> Self {
    let mut call = self;
    match call.take_phase() {
      CallPhase::Replaying { mut replay, held } => {
        loop {
          if call.run.as_ref().is_some_and(CodemodeRunHandle::finished) {
            break;
          }
          let Some((id, at)) = call
            .replayed
            .get(replay.next_replayed)
            .map(|entry| (entry.id, entry.at))
          else {
            break;
          };
          let Some(outcome) = replay.ready.remove(&id) else {
            break;
          };
          replay.next_replayed += 1;
          let seq = replay.next_replayed as u64;
          let delivered = match &call.run {
            Some(run) => run.deliver(seq, at, id, &outcome),
            None => break,
          };
          if let Err(error) = delivered {
            call.phase = CallPhase::Replaying { replay, held };
            return call.fail(SessionError::error(error.to_string()));
          }
        }
        call.phase = CallPhase::Replaying { replay, held };
        call
      }
      CallPhase::Gated {
        pending,
        replay,
        held,
      } => {
        call.phase = CallPhase::Gated {
          pending,
          replay,
          held,
        };
        call
      }
      phase @ (CallPhase::Releasing { .. }
      | CallPhase::Live { .. }
      | CallPhase::Ended { .. }
      | CallPhase::Failed { .. }) => {
        call.phase = phase;
        call
      }
    }
  }

  #[allow(clippy::too_many_lines)] // One ordered idle-acknowledge transition table across every phase.
  fn on_idle(self, seq: u64, issued: u64) -> Self {
    match self.phase.terminal() {
      Terminal::Ended | Terminal::Failed => return self,
      Terminal::No => {}
    }
    if self.run.as_ref().is_some_and(CodemodeRunHandle::finished) {
      return self;
    }
    let mut call = self;
    if let Some(recorded) = (call.attempt == Attempt::Rerun)
      .then(|| recorded_issued(&call.replayed, call.first_issued, seq))
      .flatten()
      .filter(|recorded| *recorded != issued)
    {
      let message = if seq == 0 {
        format!("its first run made {issued} calls, where it had made {recorded}")
      } else {
        format!("after result {seq} it had made {issued} calls, where it had made {recorded}")
      };
      return call.diverge(&message);
    }
    call.acks.insert(seq, issued);
    match call.take_phase() {
      CallPhase::Gated {
        pending,
        replay,
        held,
      } => {
        if call.replayed.is_empty() {
          call.phase = CallPhase::Gated {
            pending,
            replay,
            held,
          };
          if seq == 0 && call.attempt == Attempt::Rerun {
            call = call.gate(Gated::Release);
          }
          if seq == call.journal_length {
            call = call.pump();
          }
          return call;
        }
        if seq != replay.next_replayed as u64 {
          call.phase = CallPhase::Gated {
            pending,
            replay,
            held,
          };
          return call;
        }
        let Some(next_id) = call
          .replayed
          .get(replay.next_replayed)
          .map(|entry| entry.id)
        else {
          call.phase = CallPhase::Gated {
            pending,
            replay,
            held,
          };
          return call;
        };
        call.phase = CallPhase::Gated {
          pending,
          replay,
          held,
        };
        if next_id > issued {
          let message = format!("it waits without making call {next_id}, which it made before");
          return call.diverge(&message);
        }
        call
      }
      CallPhase::Replaying { replay, held } => {
        if seq != replay.next_replayed as u64 {
          call.phase = CallPhase::Replaying { replay, held };
          return call;
        }
        let Some(next_id) = call
          .replayed
          .get(replay.next_replayed)
          .map(|entry| entry.id)
        else {
          // Caught up: the VM processed everything delivered and waits.
          call.phase = CallPhase::Releasing { held };
          call = call.pump();
          call = call.gate(Gated::Release);
          return call;
        };
        call.phase = CallPhase::Replaying { replay, held };
        if next_id > issued {
          let message = format!("it waits without making call {next_id}, which it made before");
          return call.diverge(&message);
        }
        call
      }
      phase @ (CallPhase::Releasing { .. } | CallPhase::Live { .. }) => {
        call.phase = phase;
        if seq == 0 && call.attempt == Attempt::Rerun {
          call = call.gate(Gated::Release);
        }
        if seq == call.journal_length {
          call = call.pump();
        }
        call
      }
      phase @ (CallPhase::Ended { .. } | CallPhase::Failed { .. }) => {
        call.phase = phase;
        call
      }
    }
  }

  /// Let the held calls launch, and later live calls, each once its issued
  /// count is committed. On a rerun, an earlier attempt may have admitted
  /// some of them under their keys, as other calls: all held calls are
  /// checked first, and a divergence launches none.
  fn release(self) -> Self {
    match self.phase.terminal() {
      Terminal::Ended | Terminal::Failed => return self,
      Terminal::No => {}
    }
    if self.run.as_ref().is_some_and(CodemodeRunHandle::finished) {
      return self;
    }
    let mut call = self;
    match call.take_phase() {
      CallPhase::Releasing { held } => match call.attempt {
        Attempt::First => {
          call.phase = CallPhase::Releasing { held: Vec::new() };
          call.finish_release(held)
        }
        Attempt::Rerun => {
          call.phase = CallPhase::Releasing { held: Vec::new() };
          call.start_release_check(held)
        }
      },
      CallPhase::Live { waiting } => {
        call.phase = CallPhase::Live { waiting };
        match call.attempt {
          Attempt::First => call.launch_covered(),
          Attempt::Rerun => call.start_release_check(Vec::new()),
        }
      }
      phase @ (CallPhase::Gated { .. }
      | CallPhase::Replaying { .. }
      | CallPhase::Ended { .. }
      | CallPhase::Failed { .. }) => {
        call.phase = phase;
        call
      }
    }
  }

  fn start_release_check(self, calls: Vec<CodemodeHostCall>) -> Self {
    let call = self;
    let (api, cx) = (Arc::clone(&call.api), call.cx.clone());
    call.commits.push(
      async move {
        let checked = check_held(&api, &calls, &cx).await;
        let (result, other) =
          checked.map_or_else(|error| (Err(error), None), |other| (Ok(()), other));
        Work {
          result,
          action: WorkAction::Released { calls, other },
        }
      }
      .boxed(),
    );
    call
  }

  fn finish_release(self, calls: Vec<CodemodeHostCall>) -> Self {
    let mut call = self;
    match call.take_phase() {
      CallPhase::Releasing { mut held } => {
        let mut waiting = calls;
        waiting.append(&mut held);
        call.phase = CallPhase::Live { waiting };
        call.launch_covered()
      }
      CallPhase::Live { mut waiting } => {
        waiting.extend(calls);
        call.phase = CallPhase::Live { waiting };
        call.launch_covered()
      }
      phase @ (CallPhase::Gated { .. }
      | CallPhase::Replaying { .. }
      | CallPhase::Ended { .. }
      | CallPhase::Failed { .. }) => {
        call.phase = phase;
        call
      }
    }
  }

  /// Launch the waiting calls whose issued count is committed.
  fn launch_covered(self) -> Self {
    let mut call = self;
    match call.take_phase() {
      CallPhase::Live { waiting } => {
        if call.run.as_ref().is_some_and(CodemodeRunHandle::finished) {
          call.phase = CallPhase::Live { waiting };
          return call;
        }
        let durable = call.durable_issued;
        let (covered, waiting): (Vec<_>, Vec<_>) =
          waiting.into_iter().partition(|call| call.id <= durable);
        call.phase = CallPhase::Live { waiting };
        for pending in covered {
          call.launch(pending);
        }
        call
      }
      CallPhase::Gated {
        pending,
        replay,
        held,
      } => {
        call.phase = CallPhase::Gated {
          pending,
          replay,
          held,
        };
        call
      }
      CallPhase::Replaying { replay, held } => {
        call.phase = CallPhase::Replaying { replay, held };
        call
      }
      CallPhase::Releasing { held } => {
        call.phase = CallPhase::Releasing { held };
        call
      }
      CallPhase::Ended { result } => {
        call.phase = CallPhase::Ended { result };
        call
      }
      CallPhase::Failed { error } => {
        call.phase = CallPhase::Failed { error };
        call
      }
    }
  }

  fn launch(&self, call: CodemodeHostCall) {
    let running = match call.target {
      CodemodeCallTarget::Tool => self.call_tool(&call),
      CodemodeCallTarget::Global => self.call_global(&call),
    };
    self.calls.push(
      async move {
        let done = running.await;
        CallCompletion {
          call,
          at: Some(now_ms()),
          done,
        }
      }
      .boxed(),
    );
  }

  fn call_tool(&self, call: &CodemodeHostCall) -> BoxFuture<'static, SessionResult<CallDone>> {
    let name = call.name.clone();
    let structured = self
      .start
      .tools
      .iter()
      .any(|tool| tool.name == name && tool.structured);
    let args = if let Some(JsonValue::Object(object)) = &call.args {
      object
        .iter()
        .map(|(key, value)| (key.to_owned(), serde_json::Value::from(value)))
        .collect()
    } else if call.args.is_some() {
      return futures::future::ready(Ok(CallDone::rejected(format!(
        "Tool {name} arguments must be an object"
      ))))
      .boxed();
    } else {
      PiJsonObject::new()
    };
    let model = is_internal_tool(&name);
    let (api, cx) = (Arc::clone(&self.api), self.cx.clone());
    let slots = Arc::clone(&self.model_slots);
    let stopped = Arc::clone(&self.stopped_flag);
    let run = self.run().clone();
    let key = call_key(call.id);
    async move {
      let _slot = if model {
        let permit = slots.acquire_owned().await.map_err(SessionError::other)?;
        if stopped.load(Ordering::SeqCst) || run.finished() {
          return Err(SessionError::error("The script has ended"));
        }
        Some(permit)
      } else {
        None
      };
      let options = ExecuteToolOptions {
        key: Some(key),
        progress: None,
      };
      let result = api.execute_tool(&name, args, &cx, options).await?;
      Ok(CallDone {
        outcome: outcome_of(&name, structured, &result),
        result: Some(result),
      })
    }
    .boxed()
  }

  fn call_global(&self, call: &CodemodeHostCall) -> BoxFuture<'static, SessionResult<CallDone>> {
    if DISCOVERY_GLOBALS.contains(&call.name.as_str()) {
      let done = discover(&self.start, &call.name, call.args.as_ref()).map_or_else(
        |error| CallDone::rejected(error.to_string()),
        CallDone::resolved,
      );
      return futures::future::ready(Ok(done)).boxed();
    }
    let cx = self.cx.clone();
    if CATALOG_GLOBALS.contains(&call.name.as_str()) {
      let name = call.name.clone();
      let args = call.args.clone();
      let models = self.api.models();
      return async move {
                global_result(&cx, catalog_call(&name, args.as_ref(), &models, &cx).await)
            }
            .boxed();
    }
    let Some(global) = self
      .options
      .globals
      .iter()
      .find(|global| global.name == call.name)
    else {
      let message = format!("Unknown global {}", call.name);
      return futures::future::ready(Ok(CallDone::rejected(message))).boxed();
    };
    let running = (global.execute)(call.args.clone(), Arc::clone(&self.api), cx.clone());
    async move { global_result(&cx, running.await) }.boxed()
  }

  /// A tool call ended: its row gets its status, duration, and error (an
  /// error result is an error row, also when the script got its value).
  fn finish_tool(&mut self, id: u64, done: &CallDone) {
    let Some(row) = self.rows.get_mut(&id) else {
      return;
    };
    if let Some(result) = &done.result {
      if row.name == script_tool_name(GENERATE_IMAGES_TOOL) {
        self.generated_images += count_images(result.structured_output.as_ref());
      }
      row.duration_ms = result.duration_ms;
      if !result.is_error {
        row.status = CodemodeCallStatus::Ok;
        return;
      }
    }
    row.status = CodemodeCallStatus::Error;
    let diagnostics;
    let error = if let CodemodeOutcome::Err { message, .. } = &done.outcome {
      message.as_str()
    } else {
      diagnostics = done.result.as_ref().map_or_default(error_diagnostics);
      diagnostics.as_str()
    };
    if !error.is_empty() {
      row.error = Some(cut(error, ERROR_PREVIEW_CHARS));
    }
  }

  /// Journal finished calls and acknowledged counts in one commit, then
  /// deliver the calls and launch the calls the counts cover; one commit in
  /// flight at a time, so what arrives meanwhile goes into the next.
  fn pump(self) -> Self {
    match self.phase.terminal() {
      Terminal::Ended | Terminal::Failed => return self,
      Terminal::No => {}
    }
    if self.run.as_ref().is_some_and(CodemodeRunHandle::finished) {
      return self;
    }
    if self.pump_commit == PumpCommit::InFlight {
      return self;
    }
    if self.queue.is_empty() && self.acks.is_empty() {
      return self;
    }
    let mut call = self;
    call.pump_commit = PumpCommit::InFlight;
    let mut batch = std::mem::take(&mut call.queue);
    let counts = std::mem::take(&mut call.acks);
    let issued = counts.values().copied().max().unwrap_or_default();
    let entries: Vec<JournalEntry> = batch
      .iter_mut()
      .map(|item| JournalEntry {
        id: item.id,
        at: item.at,
        issued_after: None,
        global: item.global.take(),
      })
      .collect();
    let task_id = call.api.task_id();
    let committed = call.api.commit(
      move |tx| async move {
        let journal = tx.doc(&CODEMODE_JOURNAL_DOC, task_id).await?;
        let list = journal.child("entries")?;
        for (seq, issued) in counts {
          let entry;
          let (record, field) = if seq == 0 {
            (&journal, "firstIssued")
          } else {
            let index = result_index(seq - 1);
            if index >= list.len()? {
              continue;
            }
            entry = list.child(index)?;
            (&entry, "issuedAfter")
          };
          if record.get(field)?.is_none() {
            record.set(field, to_json(&issued)?)?;
          }
        }
        for entry in &entries {
          list.push([to_json(entry)?])?;
        }
        Ok(())
      },
      &call.cx,
    );
    call.commits.push(
      async move {
        Work {
          result: committed.await,
          action: WorkAction::Pumped { batch, issued },
        }
      }
      .boxed(),
    );
    call
  }

  /// The script's own outcome, stored with its store writes in one
  /// transaction.
  async fn finish(self, result: CodemodeResult) -> SessionResult<ToolExecutionResult> {
    let CodemodeCall {
      api,
      cx,
      tokenizer,
      start,
      replayed,
      attempt,
      first_issued,
      aborted,
      generated_images,
      rows,
      phase,
      ..
    } = self;
    match phase {
      CallPhase::Failed { error } => return Err(error),
      CallPhase::Ended { result } => return Ok(result),
      CallPhase::Gated { .. }
      | CallPhase::Replaying { .. }
      | CallPhase::Releasing { .. }
      | CallPhase::Live { .. } => {}
    }
    if let Some(reason) = abort_reason(&cx) {
      return Err(SessionError::Aborted(reason));
    }
    if let CodemodeEnding::Failed(error) = &result.ending {
      if error.kind == CodemodeErrorKind::Aborted && aborted == RunAbort::NotAborted {
        if let Some(signal) = cx.abort_signal() {
          return Err(SessionError::Aborted(signal.cancelled().await));
        }
        return Err(SessionError::error(
          "The code mode sandbox was closed while the script ran",
        ));
      }
    }
    // A replay that ends where the live run went on is a divergence.
    if let Some(during) = result.during.filter(|_| attempt == Attempt::Rerun) {
      let seq = result_index(during.seq);
      let continued = recorded_issued(&replayed, first_issued, during.seq).is_some()
        || (seq == 0 && !replayed.is_empty())
        || replayed
          .get(seq..)
          .is_some_and(|later| later.iter().any(|entry| entry.id > during.issued));
      if continued {
        let message = format!(
          "it ended after result {}, where it went on before.",
          during.seq
        );
        return decide_outcome(&api, &cx, &rows, divergence(&message)).await;
      }
    }
    complete_script(api, cx, tokenizer, start, generated_images, rows, result).await
  }
}

/// The rows in call order; calls still running when the script ended
/// were cancelled.
fn details_of(rows: &BTreeMap<u64, CodemodeNestedCall>) -> CodemodeToolDetails {
  CodemodeToolDetails {
    calls: rows
      .values()
      .map(|row| match row.status {
        CodemodeCallStatus::Running => CodemodeNestedCall {
          status: CodemodeCallStatus::Cancelled,
          ..row.clone()
        },
        CodemodeCallStatus::Ok | CodemodeCallStatus::Error | CodemodeCallStatus::Cancelled => {
          row.clone()
        }
      })
      .collect(),
    full_output_path: None,
  }
}

/// Result zero is the first run; subsequent counts live on their entries.
fn recorded_issued(replayed: &[JournalEntry], first_issued: Option<u64>, seq: u64) -> Option<u64> {
  if seq == 0 {
    first_issued
  } else {
    replayed.get(result_index(seq - 1))?.issued_after
  }
}

/// Store a decided outcome unless one is stored.
fn store_decided(
  api: &Arc<dyn ToolExecutionApi>,
  cx: &Context,
  result: ToolExecutionResult,
) -> BoxFuture<'static, SessionResult<()>> {
  let task_id = api.task_id();
  api.commit(
    move |tx| async move {
      let run = tx.doc(&CODEMODE_RUN_DOC, task_id).await?;
      if run.get("result")?.is_none() {
        run.set("result", to_json(&result)?)?;
      }
      Ok(())
    },
    cx,
  )
}

/// Store an outcome the call decided and return it with the call's rows.
async fn decide_outcome(
  api: &Arc<dyn ToolExecutionApi>,
  cx: &Context,
  rows: &BTreeMap<u64, CodemodeNestedCall>,
  decided: ToolExecutionResult,
) -> SessionResult<ToolExecutionResult> {
  let result = ToolExecutionResult {
    details: Some(to_json(&details_of(rows)).unwrap_or_else(|_| JsonValue::object())),
    ..decided
  };
  store_decided(api, cx, result.clone()).await?;
  Ok(result)
}

/// The script's own outcome, stored with its store writes in one
/// transaction.
async fn complete_script(
  api: Arc<dyn ToolExecutionApi>,
  cx: Context,
  tokenizer: Arc<Tokenizer>,
  start: Arc<CodemodeStart>,
  generated_images: u64,
  rows: BTreeMap<u64, CodemodeNestedCall>,
  result: CodemodeResult,
) -> SessionResult<ToolExecutionResult> {
  let details = details_of(&rows);
  let files = RunFiles {
    api: Arc::clone(&api),
    env: api.env(),
    cx: cx.clone(),
    directory: OnceCell::new(),
  };
  let formatted = format_result(
    &result,
    FormatOptions {
      generated_images,
      wall_ms: now_ms() - start.started_at,
      max_output_tokens: start.max_output_tokens,
      calls: &details.calls,
      limits: OUTPUT_LIMITS,
      tokenizer: Arc::clone(&tokenizer),
    },
    &files,
  )
  .await;
  let details = CodemodeToolDetails {
    full_output_path: formatted.full_output_path,
    ..details
  };
  let (is_error, writes) = match result.ending {
    CodemodeEnding::Completed { store_writes, .. } => (false, Some(store_writes)),
    CodemodeEnding::Failed(_) => (true, None),
  };
  let tool = ToolExecutionResult {
    output: Some(formatted.content),
    is_error: Some(is_error),
    details: Some(to_json(&details)?),
    ..ToolExecutionResult::default()
  };
  let task_id = api.task_id();
  let conversation_id = api.conversation_id();
  api
    .commit(
      move |tx| async move {
        let run = tx.doc(&CODEMODE_RUN_DOC, task_id).await?;
        if let Some(stored) = run.get("result")? {
          return Ok(from_json(&stored.to_value()?)?);
        }
        run.set("result", to_json(&tool)?)?;
        if let Some(writes) =
          writes.filter(|writes| !writes.set.is_empty() || !writes.delete.is_empty())
        {
          let store = tx.doc(&CODEMODE_STORE_DOC, conversation_id).await?;
          let values = store.child("values")?;
          for key in &writes.delete {
            values.delete(key.as_str())?;
          }
          for (key, value) in writes.set {
            values.set(key, value)?;
          }
        }
        Ok(tool)
      },
      &cx,
    )
    .await
}

/// A catalog or host global rejects in the script unless the call was aborted.
fn global_result(
  cx: &Context,
  result: Result<Option<JsonValue>, impl std::fmt::Display>,
) -> SessionResult<CallDone> {
  let message = match result {
    Ok(value) => return Ok(CallDone::resolved(value)),
    Err(error) => error.to_string(),
  };
  if let Some(reason) = abort_reason(cx) {
    Err(SessionError::Aborted(reason))
  } else {
    Ok(CallDone::rejected(message))
  }
}

async fn check_held(
  api: &Arc<dyn ToolExecutionApi>,
  calls: &[CodemodeHostCall],
  cx: &Context,
) -> SessionResult<Option<(usize, String)>> {
  let reader: &dyn crate::types::DocumentReader = api.as_ref();
  for (index, call) in calls.iter().enumerate() {
    let Some(task_id) = nested_call_task(reader, api.task_id(), &call_key(call.id), cx).await?
    else {
      continue;
    };
    let Some(record) = api.get_task(task_id, cx).await? else {
      continue;
    };
    let Ok(ToolTaskInput::Nested { call: made, .. }) = from_json::<ToolTaskInput>(&record.input)
    else {
      continue;
    };
    let made_arguments = to_json(&made.arguments)?;
    let arguments = call.args.clone().unwrap_or_else(JsonValue::object);
    if call.target != CodemodeCallTarget::Tool
      || made.name != call.name
      || made_arguments != arguments
    {
      let description =
        describe_call_of(CodemodeCallTarget::Tool, &made.name, Some(&made_arguments));
      return Ok(Some((index, description)));
    }
  }
  Ok(None)
}

fn output_dir(item: Option<DraftItem>) -> Option<String> {
  item.and_then(|item| {
    item
      .as_value()
      .and_then(JsonValue::as_str)
      .map(str::to_owned)
  })
}

struct RunFiles {
  api: Arc<dyn ToolExecutionApi>,
  env: Option<Arc<dyn ExecutionEnv>>,
  cx: Context,
  directory: OnceCell<String>,
}

impl RunFiles {
  async fn directory(&self, env: &Arc<dyn ExecutionEnv>) -> Result<String, OutputWriteError> {
    let task_id = self.api.task_id();
    let recorded = self
      .api
      .commit(
        move |tx| async move {
          let run = tx.doc(&CODEMODE_RUN_DOC, task_id).await?;
          Ok(output_dir(run.get("outputDir")?))
        },
        &self.cx,
      )
      .await
      .map_err(|source| OutputWriteError::Directory { source })?;
    if let Some(recorded) = recorded {
      return Ok(recorded);
    }
    let created = env
      .create_temp_dir(Some("pi-codemode-"), &self.cx)
      .await
      .map_err(|source| OutputWriteError::File { source })?;
    self
      .api
      .commit(
        move |tx| async move {
          let run = tx.doc(&CODEMODE_RUN_DOC, task_id).await?;
          if let Some(recorded) = output_dir(run.get("outputDir")?) {
            return Ok(recorded);
          }
          run.set("outputDir", created.as_str())?;
          Ok(created)
        },
        &self.cx,
      )
      .await
      .map_err(|source| OutputWriteError::Directory { source })
  }
}

impl OutputFiles for RunFiles {
  async fn write(&self, name: &str, data: &[u8]) -> Result<String, OutputWriteError> {
    let Some(env) = &self.env else {
      return Err(OutputWriteError::NoEnvironment);
    };
    let directory = self
      .directory
      .get_or_try_init(|| self.directory(env))
      .await?;
    let path = format!("{directory}/{name}");
    env
      .write_file(&path, data, &self.cx)
      .await
      .map_err(|source| OutputWriteError::File { source })?;
    Ok(path)
  }
}
