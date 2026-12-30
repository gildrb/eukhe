mod vm;

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use eukhe_chord::json::JsonValue;
use indexmap::IndexMap;
use tokio::sync::{mpsc as async_mpsc, oneshot, Notify};

use self::vm::{run_vm, VmCommand, VmData, VmDelivery, VmDone, VmDoneOutcome, VmMessage};
use super::identifier::{is_codemode_identifier, to_codemode_identifier};
use super::types::{
  CodemodeDeclaredGlobal, CodemodeDeclaredTool, CodemodeDuring, CodemodeEnding, CodemodeError,
  CodemodeErrorKind, CodemodeHostCall, CodemodeOutcome, CodemodeOutputItem, CodemodeResult,
  CodemodeStoreWrites,
};

const ENGINE: &str = "rquickjs 0.15.0";

const DETERMINISTIC_VERSION: u32 = 1;

const MAX_STACK_BYTES: usize = 1024 * 1024;

const VM_THREAD_STACK_BYTES: usize = 8 * 1024 * 1024;

const RESERVED_GLOBALS: [&str; 9] = [
  "tools",
  "ALL_TOOLS",
  "console",
  "text",
  "image",
  "exit",
  "globalThis",
  "store",
  "load",
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CodemodeSandboxOptions {
  pub memory_limit_bytes: Option<usize>,
}

#[derive(Clone)]
pub struct CodemodeSandbox {
  inner: Arc<SandboxInner>,
}

struct SandboxInner {
  options: CodemodeSandboxOptions,
  fingerprint: String,
  prelude: Prelude,
  compatible_fingerprint: Option<String>,
  closed: AtomicBool,
  running: Mutex<Vec<Weak<RunControl>>>,
}

#[derive(Clone)]
pub(super) enum Prelude {
  Original,
  StoreBoundaryV1(Arc<str>),
}

impl Prelude {
  fn source(&self) -> &str {
    match self {
      Self::Original => vm::PRELUDE_SOURCE,
      Self::StoreBoundaryV1(source) => source,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("The v1 store replay boundary does not match this sandbox prelude")]
pub struct CodemodeStoreReplayError;

impl std::fmt::Debug for CodemodeSandbox {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter
      .debug_struct("CodemodeSandbox")
      .field("options", &self.inner.options)
      .field("fingerprint", &self.inner.fingerprint)
      .finish_non_exhaustive()
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodemodeRunOptions {
  pub started_at: f64,
  pub seed: u32,
  pub tools: Vec<CodemodeDeclaredTool>,
  pub globals: Vec<CodemodeDeclaredGlobal>,
  pub store: IndexMap<String, JsonValue>,
  pub timeout_ms: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CodemodeStartError {
  #[error("Sandbox is closed")]
  Closed,
  #[error("startedAt must be a non-negative number of milliseconds since the epoch")]
  StartedAt,
  #[error("Tool names must be unique")]
  DuplicateTool,
  #[error("Tool script names must be unique")]
  DuplicateScriptName,
  #[error("Invalid global name \"{0}\"")]
  InvalidGlobal(String),
  #[error("Global \"{0}\" is already registered")]
  DuplicateGlobal(String),
  #[error("Global \"{0}\" conflicts with the namespace \"{0}\"")]
  GlobalNamespace(String),
  #[error("The sandbox thread could not start: {0}")]
  Thread(String),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CodemodeDeliverError {
  #[error("The clock value of result {0} is not a finite number")]
  Clock(u64),
  #[error("Result number {0} is not a positive integer used once")]
  Seq(u64),
  #[error("Call {0} is not waiting for a result")]
  NotWaiting(u64),
}

#[derive(Debug, Clone, PartialEq)]
pub enum CodemodeRunEvent {
  Started { fingerprint: String },
  Call(CodemodeHostCall),
  Idle { seq: u64, issued: u64 },
  Finished(CodemodeResult),
}

pub struct CodemodeRun {
  events: async_mpsc::UnboundedReceiver<CodemodeRunEvent>,
  handle: CodemodeRunHandle,
}

impl CodemodeRun {
  pub async fn next_event(&mut self) -> Option<CodemodeRunEvent> {
    self.events.recv().await
  }

  #[must_use]
  pub fn handle(&self) -> CodemodeRunHandle {
    self.handle.clone()
  }
}

#[derive(Clone)]
pub struct CodemodeRunHandle {
  control: Arc<RunControl>,
}

struct RunControl {
  state: Mutex<RunState>,
  commands: Mutex<mpsc::Sender<VmCommand>>,
  stop: Arc<AtomicBool>,
  abort: Notify,
}

#[derive(Default)]
struct RunState {
  finished: bool,
  delivered: HashSet<u64>,
  pending: HashSet<u64>,
  abort: Option<String>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl CodemodeRunHandle {
  #[must_use]
  pub fn finished(&self) -> bool {
    lock(&self.control.state).finished
  }

  /// # Errors
  pub fn deliver(
    &self,
    seq: u64,
    now: f64,
    id: u64,
    outcome: &CodemodeOutcome,
  ) -> Result<(), CodemodeDeliverError> {
    let mut state = lock(&self.control.state);
    if state.finished {
      return Ok(());
    }
    if !now.is_finite() {
      return Err(CodemodeDeliverError::Clock(seq));
    }
    if seq == 0 || state.delivered.contains(&seq) {
      return Err(CodemodeDeliverError::Seq(seq));
    }
    if !state.pending.contains(&id) {
      return Err(CodemodeDeliverError::NotWaiting(id));
    }
    let (ok, payload, properties) = match outcome {
      CodemodeOutcome::Ok { value } => (true, value.as_ref().map(ToString::to_string), None),
      CodemodeOutcome::Err {
        message,
        properties,
      } => (
        false,
        Some(message.clone()),
        properties
          .as_ref()
          .map(|properties| JsonValue::Object(Arc::new(properties.clone())).to_string()),
      ),
    };
    state.delivered.insert(seq);
    state.pending.remove(&id);
    drop(state);
    let _ = lock(&self.control.commands).send(VmCommand::Deliver(VmDelivery {
      seq,
      now,
      id,
      ok,
      payload,
      properties,
    }));
    Ok(())
  }

  pub fn abort(&self, message: impl Into<String>) {
    {
      let mut state = lock(&self.control.state);
      if state.finished || state.abort.is_some() {
        return;
      }
      state.abort = Some(message.into());
    }
    self.control.abort.notify_one();
  }
}

fn sandbox_fingerprint(options: CodemodeSandboxOptions, prelude: &str) -> String {
  format!(
    "{ENGINE}, glue {}, deterministic {DETERMINISTIC_VERSION}, stack {MAX_STACK_BYTES}, heap {}",
    fnv1a(&[vm::HOST_SOURCE, prelude]),
    options
      .memory_limit_bytes
      .map_or_else(|| "none".to_owned(), |limit| limit.to_string()),
  )
}

impl CodemodeSandbox {
  #[must_use]
  pub fn new(options: CodemodeSandboxOptions) -> Self {
    Self::using_prelude(options, Prelude::Original)
  }

  fn using_prelude(options: CodemodeSandboxOptions, prelude: Prelude) -> Self {
    let fingerprint = sandbox_fingerprint(options, prelude.source());
    let compatible_fingerprint = match &prelude {
      Prelude::Original => None,
      Prelude::StoreBoundaryV1(_) => Some(sandbox_fingerprint(options, vm::PRELUDE_SOURCE)),
    };
    Self {
      inner: Arc::new(SandboxInner {
        options,
        fingerprint,
        prelude,
        compatible_fingerprint,
        closed: AtomicBool::new(false),
        running: Mutex::new(Vec::new()),
      }),
    }
  }

  /// # Errors
  pub fn with_store_replay_boundary_v1(&self) -> Result<Self, CodemodeStoreReplayError> {
    const AT: &str = "\tfunction serializeWrites() {";
    let Some((before, after)) = vm::PRELUDE_SOURCE.split_once(AT) else {
      return Err(::core::convert::Into::into(CodemodeStoreReplayError));
    };
    if after.contains(AT) {
      return Err(CodemodeStoreReplayError);
    }
    let source = format!("{before}{}{AT}{after}", vm::STORE_BOUNDARY_V1_SOURCE);
    Ok(Self::using_prelude(
      self.inner.options,
      Prelude::StoreBoundaryV1(Arc::from(source)),
    ))
  }

  pub(crate) fn accepts_fingerprint(&self, recorded: &str, observed: &str) -> bool {
    observed == self.fingerprint()
      && (recorded == observed || self.inner.compatible_fingerprint.as_deref() == Some(recorded))
  }

  #[must_use]
  pub fn fingerprint(&self) -> &str {
    &self.inner.fingerprint
  }

  /// # Errors
  #[expect(
    clippy::needless_pass_by_value,
    reason = "mirrors upstream `start(code, options)`: a run owns its options"
  )]
  pub fn start(
    &self,
    code: &str,
    options: CodemodeRunOptions,
  ) -> Result<CodemodeRun, CodemodeStartError> {
    if self.inner.closed.load(Ordering::SeqCst) {
      return Err(CodemodeStartError::Closed);
    }
    if !options.started_at.is_finite() || options.started_at < 0.0 {
      return Err(CodemodeStartError::StartedAt);
    }
    let mut names = HashSet::with_capacity(options.tools.len());
    if options.tools.iter().any(|tool| !names.insert(&tool.name)) {
      return Err(CodemodeStartError::DuplicateTool);
    }
    names.clear();
    if options
      .tools
      .iter()
      .any(|tool| !names.insert(&tool.js_name))
    {
      return Err(CodemodeStartError::DuplicateScriptName);
    }
    check_globals(&options.globals)?;
    let data = VmData {
      code: code.to_owned(),
      tools_json: tools_json(&options.tools),
      globals_json: globals_json(&options.globals),
      store_json: store_json(&options.store),
      memory_limit_bytes: self.inner.options.memory_limit_bytes,
      max_stack_bytes: MAX_STACK_BYTES,
      started_at: options.started_at,
      seed: options.seed,
      fingerprint: self.inner.fingerprint.clone(),
      prelude: self.inner.prelude.clone(),
    };
    let (post, messages) = async_mpsc::unbounded_channel();
    let (commands, received) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let (stopped, vm_stopped) = oneshot::channel::<()>();
    let vm_stop = Arc::clone(&stop);
    std::thread::Builder::new()
      .name("codemode-vm".to_owned())
      .stack_size(VM_THREAD_STACK_BYTES)
      .spawn(move || {
        run_vm(data, &post, &received, &vm_stop);
        drop(stopped);
      })
      .map_err(|error| CodemodeStartError::Thread(error.to_string()))?;
    let control = Arc::new(RunControl {
      state: Mutex::new(RunState::default()),
      commands: Mutex::new(commands),
      stop,
      abort: Notify::new(),
    });
    {
      let mut running = lock(&self.inner.running);
      running.retain(|run| run.strong_count() > 0);
      running.push(Arc::downgrade(&control));
    }
    let (events, event_receiver) = async_mpsc::unbounded_channel();
    let execution = Execution {
      control: Arc::clone(&control),
      events,
      output: Vec::new(),
    };
    tokio::spawn(execution.run(messages, vm_stopped, options.timeout_ms));
    Ok(CodemodeRun {
      events: event_receiver,
      handle: CodemodeRunHandle { control },
    })
  }

  pub fn close(&self) {
    self.inner.closed.store(true, Ordering::SeqCst);
    let running: Vec<Arc<RunControl>> = lock(&self.inner.running)
      .drain(..)
      .filter_map(|run| run.upgrade())
      .collect();
    for control in running {
      CodemodeRunHandle { control }.abort("Sandbox closed");
    }
  }
}

fn fnv1a(parts: &[&str]) -> String {
  let mut hash: u32 = 0x811c_9dc5;
  for unit in parts.iter().flat_map(|part| part.encode_utf16()) {
    hash ^= u32::from(unit);
    hash = hash.wrapping_mul(0x0100_0193);
  }
  format!("{hash:08x}")
}

fn check_globals(globals: &[CodemodeDeclaredGlobal]) -> Result<(), CodemodeStartError> {
  let mut names = HashSet::new();
  let mut namespaces = Vec::new();
  for global in globals {
    let parts: Vec<&str> = global.name.split('.').collect();
    if parts.len() > 2
      || !parts.iter().all(|part| is_codemode_identifier(part))
      || RESERVED_GLOBALS.contains(&parts[0])
    {
      return Err(CodemodeStartError::InvalidGlobal(global.name.clone()));
    }
    if !names.insert(global.name.as_str()) {
      return Err(CodemodeStartError::DuplicateGlobal(global.name.clone()));
    }
    if parts.len() == 2 {
      namespaces.push(parts[0]);
    }
  }
  if let Some(name) = namespaces.into_iter().find(|name| names.contains(name)) {
    Err(CodemodeStartError::GlobalNamespace(name.to_owned()))
  } else {
    Ok(())
  }
}

fn tools_json(tools: &[CodemodeDeclaredTool]) -> String {
  let items: Vec<serde_json::Value> = tools
    .iter()
    .map(|tool| {
      let js_name = if tool.js_name.is_empty() {
        to_codemode_identifier(&tool.name)
      } else {
        tool.js_name.clone()
      };
      serde_json::json!({ "name": tool.name, "jsName": js_name, "description": tool.description })
    })
    .collect();
  serde_json::Value::Array(items).to_string()
}

fn globals_json(globals: &[CodemodeDeclaredGlobal]) -> String {
  let items: Vec<serde_json::Value> = globals
    .iter()
    .map(|global| serde_json::json!({ "name": global.name, "spread": global.spread }))
    .collect();
  serde_json::Value::Array(items).to_string()
}

fn store_json(store: &IndexMap<String, JsonValue>) -> String {
  let mut object = serde_json::Map::new();
  for (key, value) in store {
    object.insert(key.clone(), serde_json::Value::String(value.to_string()));
  }
  serde_json::Value::Object(object).to_string()
}

struct BridgeError(String);

fn parse_bridge_json(json: &str, what: &str) -> Result<JsonValue, BridgeError> {
  JsonValue::parse(json).map_err(|_| BridgeError(format!("{what} is not valid JSON")))
}

fn parse_store_writes(json: &str) -> Result<CodemodeStoreWrites, BridgeError> {
  let entries = parse_bridge_json(json, "store writes")?;
  let Some(entries) = entries.as_array() else {
    return Err(::core::convert::Into::into(BridgeError(
      "store writes are not an array".to_owned(),
    )));
  };
  let mut writes = CodemodeStoreWrites::default();
  for entry in entries {
    let malformed = || BridgeError("store writes contain a malformed entry".to_owned());
    let items = entry.as_array().ok_or_else(malformed)?;
    if let [JsonValue::String(key)] = items {
      writes.delete.push(key.to_string());
    } else if let [JsonValue::String(key), JsonValue::String(value)] = items {
      let parsed = parse_bridge_json(value, &format!("store value for {key:?}"))?;
      writes.set.insert(key.to_string(), parsed);
    } else {
      return Err(malformed());
    }
  }
  Ok(writes)
}

fn parse_script_error(json: &str) -> Result<CodemodeError, BridgeError> {
  let parsed = parse_bridge_json(json, "script error")?;
  let Some(object) = parsed.as_object() else {
    return Err(::core::convert::Into::into(BridgeError(
      "script error is not an object".to_owned(),
    )));
  };
  let malformed = || BridgeError("script error is malformed".to_owned());
  let optional = |key: &str| {
    object
      .get(key)
      .map(|value| value.as_str().map(str::to_owned).ok_or_else(malformed))
      .transpose()
  };
  let message = object
    .get("message")
    .and_then(JsonValue::as_str)
    .ok_or_else(malformed)?
    .to_owned();
  Ok(CodemodeError {
    kind: CodemodeErrorKind::Script,
    name: optional("name")?,
    message,
    stack: optional("stack")?,
  })
}

fn sandbox_error(message: String) -> CodemodeError {
  CodemodeError {
    kind: CodemodeErrorKind::Sandbox,
    name: None,
    message,
    stack: None,
  }
}

fn bridge_failure(error: &BridgeError) -> CodemodeError {
  sandbox_error(format!(
        "Sandbox bridge broken: {}. The script may have modified built-ins such as a prototype's toJSON.",
        error.0
    ))
}

struct Execution {
  control: Arc<RunControl>,
  events: async_mpsc::UnboundedSender<CodemodeRunEvent>,
  output: Vec<CodemodeOutputItem>,
}

struct Finish {
  ending: CodemodeEnding,
  during: Option<CodemodeDuring>,
}

impl Finish {
  fn failed(error: CodemodeError) -> Self {
    Self {
      ending: CodemodeEnding::Failed(error),
      during: None,
    }
  }
}

fn decode_ending(outcome: VmDoneOutcome) -> Result<CodemodeEnding, BridgeError> {
  match outcome {
    VmDoneOutcome::Failed { error } => parse_script_error(&error).map(CodemodeEnding::Failed),
    VmDoneOutcome::Completed { value, writes } => Ok(CodemodeEnding::Completed {
      value: value
        .map(|json| parse_bridge_json(&json, "return value"))
        .transpose()?,
      store_writes: parse_store_writes(&writes)?,
    }),
  }
}

impl Execution {
  async fn run(
    mut self,
    mut messages: async_mpsc::UnboundedReceiver<VmMessage>,
    vm_stopped: oneshot::Receiver<()>,
    timeout_ms: Option<f64>,
  ) {
    let deadline = timeout_ms.map(|ms| {
      tokio::time::Instant::now().checked_add(Duration::from_secs_f64(ms.max(0.0) / 1000.0))
    });
    let finish = loop {
      let timer = async {
        if let Some(Some(at)) = deadline {
          tokio::time::sleep_until(at).await;
        } else {
          std::future::pending::<()>().await;
        }
      };
      tokio::select! {
          message = messages.recv() => {
              let Some(message) = message else {
                  break Finish::failed(sandbox_error(
                      "The sandbox VM stopped without a result".to_owned(),
                  ));
              };
              if let Some(finish) = self.receive(message) {
                  break finish;
              }
          },
          () = timer => break Finish::failed(
              CodemodeError {
                  kind: CodemodeErrorKind::Timeout,
                  name: None,
                  message: format!(
                      "Execution timed out after {} ms",
                      JsonValue::try_from(timeout_ms.unwrap_or_default())
                          .map_or_else(|_| "?".to_owned(), |value| value.to_string())
                  ),
                  stack: None,
              },
          ),
          () = self.control.abort.notified() => {
              let message = lock(&self.control.state)
                  .abort
                  .clone()
                  .unwrap_or_else(|| "Execution aborted".to_owned());
              break Finish::failed(CodemodeError {
                  kind: CodemodeErrorKind::Aborted,
                  name: None,
                  message,
                  stack: None,
              });
          }
      }
    };
    {
      let mut state = lock(&self.control.state);
      state.finished = true;
      state.pending.clear();
    }
    self.control.stop.store(true, Ordering::SeqCst);
    let _ = lock(&self.control.commands).send(VmCommand::Stop);
    let _ = vm_stopped.await;
    let _ = self.events.send(CodemodeRunEvent::Finished(CodemodeResult {
      ending: finish.ending,
      output: self.output,
      during: finish.during,
    }));
  }

  fn receive(&mut self, message: VmMessage) -> Option<Finish> {
    match message {
      VmMessage::Started { fingerprint } => {
        let _ = self.events.send(CodemodeRunEvent::Started { fingerprint });
        None
      }
      VmMessage::Output(item) => {
        self.output.push(item);
        None
      }
      VmMessage::Call {
        id,
        target,
        name,
        args,
      } => {
        let args = match args
          .map(|json| parse_bridge_json(&json, "call arguments"))
          .transpose()
        {
          Ok(args) => args,
          Err(error) => return Some(Finish::failed(bridge_failure(&error))),
        };
        if !lock(&self.control.state).pending.insert(id) {
          return Some(Finish::failed(bridge_failure(&BridgeError(format!(
            "duplicate call id {id}"
          )))));
        }
        let _ = self.events.send(CodemodeRunEvent::Call(CodemodeHostCall {
          id,
          target,
          name,
          args,
        }));
        None
      }
      VmMessage::Idle { seq, issued } => {
        let _ = self.events.send(CodemodeRunEvent::Idle { seq, issued });
        None
      }
      VmMessage::Done(VmDone { outcome, during }) => {
        let during = during.map(|(seq, issued)| CodemodeDuring { seq, issued });
        let ending = decode_ending(outcome)
          .unwrap_or_else(|error| CodemodeEnding::Failed(bridge_failure(&error)));
        Some(Finish { ending, during })
      }
      VmMessage::Crash { message } => Some(Finish::failed(sandbox_error(message))),
    }
  }
}

#[cfg(test)]
mod tests;
