use std::any::Any;
use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_ai::models::Models;
use eukhe_bend::rules::once::Seen;
use eukhe_chord::context::Context;
use eukhe_chord::json::{to_json, JsonValue};
use eukhe_types::effects::EffectKind;
use eukhe_types::pi_ai::{
  JsonObject as PiJsonObject, JsonValue as PiJsonValue, Tool, ToolConstrainedSampling, ToolSchema,
  Usage, UserContentBlock,
};
use futures::future::BoxFuture;
use futures::FutureExt;
use serde::{Deserialize, Serialize};

use super::agent::Agent;
use super::conversation::ConversationHandle;
use super::data::ToolDiagnostic;
use super::registry::RegistrySnapshot;
use super::settings::ToolExecutionMode;
use crate::env::{ExecutionEnv, ShellOutputSkip, ShellOutputWindow};
use crate::harness::output::Truncation;
use crate::harness::tool::ArgDialect;
use crate::session::{SessionError, SessionResult, Tx};
use crate::tasks::{AnyTask, SettledTask, Task, TaskValue};
use crate::types::{
  AnyTaskRecord, ConversationId, DocumentObserver, DocumentReader, TaskId, TaskOwnership,
};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolControl {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub add_tools: Option<Vec<String>>,
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub terminate: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub handoff: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolExecutionResult {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub output: Option<Vec<UserContentBlock>>,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    deserialize_with = "crate::types::json_serde::present"
  )]
  pub structured_output: Option<JsonValue>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub is_error: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub details: Option<JsonValue>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub diagnostics: Option<Vec<ToolDiagnostic>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub usage: Option<Usage>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub control: Option<ToolControl>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NestedToolExecutionResult {
  pub task_id: TaskId,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    deserialize_with = "crate::types::json_serde::present"
  )]
  pub structured_output: Option<JsonValue>,
  pub is_error: bool,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    deserialize_with = "crate::types::json_serde::present"
  )]
  pub details: Option<JsonValue>,
  pub diagnostics: Vec<ToolDiagnostic>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub usage: Option<Usage>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolCaller {
  Model,
  Tools,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainedOutput {
  pub text: String,
  pub truncated: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExecuteToolOptions {
  pub key: Option<String>,
  pub progress: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolReplay {
  Safe,
  Unsafe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OutputRetain {
  Head,
  Tail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolOutputChunk<'a> {
  Text(&'a str),
  Bytes(&'a [u8]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvocationTaskOptions {
  pub ownership: TaskOwnership,
  pub background: Option<bool>,
  pub abandon_on_restart: Option<bool>,
}

pub type ToolCommitChange = Box<dyn FnOnce(Tx) -> BoxFuture<'static, SessionResult<()>> + Send>;

pub trait ToolExecutionApi: DocumentReader + DocumentObserver {
  fn task_id(&self) -> TaskId;
  fn conversation_id(&self) -> ConversationId;
  fn call_id(&self) -> &str;
  fn registry(&self) -> RegistrySnapshot;
  fn agent(&self, cx: &Context) -> BoxFuture<'static, SessionResult<Arc<Agent>>>;
  fn models(&self) -> Models;
  fn env(&self) -> Option<Arc<dyn ExecutionEnv>>;
  /// # Errors
  fn output(
    &self,
    chunk: ToolOutputChunk<'_>,
    skipped: Option<ShellOutputSkip>,
  ) -> SessionResult<()>;
  fn output_window(&self) -> Option<ShellOutputWindow>;
  fn truncation(&self) -> Truncation;
  /// # Errors
  fn retained_output(&self) -> SessionResult<RetainedOutput>;
  /// # Errors
  fn diagnostic(&self, diagnostic: ToolDiagnostic) -> SessionResult<()>;
  /// # Errors
  fn usage(&self, usage: Usage) -> SessionResult<()>;
  fn details(&self, value: JsonValue, cx: &Context) -> BoxFuture<'static, SessionResult<()>>;
  fn commit_erased(
    &self,
    change: ToolCommitChange,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<()>>;
  fn memo(&self, name: &str, cx: &Context) -> BoxFuture<'static, SessionResult<Option<JsonValue>>>;
  fn memo_or_store(
    &self,
    name: &str,
    candidate: JsonValue,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<JsonValue>>;
  /// # Errors
  fn probe(&self, record: JsonValue, cx: &Context) -> BoxFuture<'static, SessionResult<()>>;
  fn create_task_erased(
    &self,
    task: AnyTask,
    input: JsonValue,
    options: InvocationTaskOptions,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<TaskId>>;
  fn get_task(
    &self,
    id: TaskId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<AnyTaskRecord>>>;
  fn wait_for_task(
    &self,
    id: TaskId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<SettledTask>>;
  fn conversation(
    &self,
    id: ConversationId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<Arc<dyn ConversationHandle>>>>;
  fn execute_tool(
    &self,
    name: &str,
    args: PiJsonObject,
    cx: &Context,
    options: ExecuteToolOptions,
  ) -> BoxFuture<'static, SessionResult<NestedToolExecutionResult>>;
}

pub trait ToolExecutionApiExt: ToolExecutionApi {
  fn commit<T, F, Fut>(&self, change: F, cx: &Context) -> BoxFuture<'static, SessionResult<T>>
  where
    T: Send + 'static,
    F: FnOnce(Tx) -> Fut + Send + 'static,
    Fut: Future<Output = SessionResult<T>> + Send + 'static,
  {
    let slot = Arc::new(Mutex::new(None));
    let output = Arc::clone(&slot);
    let committed = self.commit_erased(
      Box::new(move |tx| {
        async move {
          let value = change(tx).await?;
          *output.lock().unwrap_or_else(PoisonError::into_inner) = Some(value);
          Ok(())
        }
        .boxed()
      }),
      cx,
    );
    async move {
      committed.await?;
      let value = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
      value.ok_or_else(|| SessionError::error("Tool commit settled without a value"))
    }
    .boxed()
  }

  fn create_task<I, S, R, H>(
    &self,
    task: &Task<I, S, R, H>,
    input: &I,
    options: InvocationTaskOptions,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<TaskId<R>>>
  where
    I: TaskValue,
    S: TaskValue,
    R: TaskValue,
    H: Send + Sync + 'static,
  {
    let input = match to_json(input) {
      Ok(input) => input,
      Err(error) => return futures::future::ready(Err(error.into())).boxed(),
    };
    let created = self.create_task_erased(task.erase(), input, options, cx);
    async move { Ok(TaskId::from_number(created.await?.get())) }.boxed()
  }
}

impl<T: ToolExecutionApi + ?Sized> ToolExecutionApiExt for T {}

pub type ToolExecute = Arc<
  dyn Fn(
      PiJsonValue,
      Arc<dyn ToolExecutionApi>,
      Context,
    ) -> BoxFuture<'static, SessionResult<ToolExecutionResult>>
    + Send
    + Sync,
>;

pub type PrepareArguments = Arc<dyn Fn(PiJsonValue) -> SessionResult<PiJsonValue> + Send + Sync>;

pub type ToolLook = Arc<dyn Fn(JsonValue) -> BoxFuture<'static, Seen> + Send + Sync>;

#[derive(Clone)]
pub struct ToolProbe {
  pub effect: EffectKind,
  pub look: ToolLook,
}

#[derive(Clone)]
pub struct ToolRegistration {
  pub name: String,
  pub description: String,
  pub parameters: ToolSchema,
  pub constrained_sampling: Option<ToolConstrainedSampling>,
  pub replay: Option<ToolReplay>,
  pub probe: Option<ToolProbe>,
  pub execution_mode: Option<ToolExecutionMode>,
  pub prepare_arguments: Option<PrepareArguments>,
  pub dialect: ArgDialect,
  pub structured_output_schema: Option<ToolSchema>,
  pub callers: Option<Vec<ToolCaller>>,
  pub truncation: Truncation,
  pub execute: ToolExecute,
  pub extra: Option<Arc<dyn Any + Send + Sync>>,
}

impl ToolRegistration {
  pub fn new<F, Fut>(
    name: impl Into<String>,
    description: impl Into<String>,
    parameters: impl Into<ToolSchema>,
    execute: F,
  ) -> Self
  where
    F: Fn(PiJsonValue, Arc<dyn ToolExecutionApi>, Context) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = SessionResult<ToolExecutionResult>> + Send + 'static,
  {
    Self {
      name: name.into(),
      description: description.into(),
      parameters: parameters.into(),
      constrained_sampling: None,
      replay: None,
      probe: None,
      execution_mode: None,
      prepare_arguments: None,
      dialect: ArgDialect::default(),
      structured_output_schema: None,
      callers: None,
      truncation: Truncation::default(),
      execute: Arc::new(move |args, api, cx| execute(args, api, cx).boxed()),
      extra: None,
    }
  }

  #[must_use]
  pub fn tool(&self) -> Tool {
    Tool {
      name: self.name.clone(),
      description: self.description.clone(),
      parameters: self.parameters.clone(),
      constrained_sampling: self.constrained_sampling.clone(),
      priority: 0,
    }
  }

  #[must_use]
  pub fn replay_of(&self) -> ToolReplay {
    self.replay.unwrap_or(ToolReplay::Unsafe)
  }

  #[must_use]
  pub fn extra<T: Any>(&self) -> Option<&T> {
    self.extra.as_deref().and_then(|extra| extra.downcast_ref())
  }

  #[must_use]
  pub fn with_extra<T: Any + Send + Sync>(mut self, value: T) -> Self {
    self.extra = Some(Arc::new(value));
    self
  }
}

impl fmt::Debug for ToolRegistration {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("ToolRegistration")
      .field("name", &self.name)
      .field("description", &self.description)
      .field("parameters", &self.parameters)
      .field("constrained_sampling", &self.constrained_sampling)
      .field("replay", &self.replay)
      .field("probe", &self.probe.is_some())
      .field("execution_mode", &self.execution_mode)
      .field("prepare_arguments", &self.prepare_arguments.is_some())
      .field("dialect", &self.dialect)
      .field("structured_output_schema", &self.structured_output_schema)
      .field("callers", &self.callers)
      .field("truncation", &self.truncation)
      .finish_non_exhaustive()
  }
}
