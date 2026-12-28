use std::fmt;
use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_chord::json::{from_json, to_json};
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::{
  AssistantMessage, AssistantMessageEvent, JsonObject as PiJsonObject, Message, ToolCall,
};
use futures::future::BoxFuture;
use futures::FutureExt;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::conversation::UserInput;
use super::data::CompactionReason;
use super::settings::ForcedTool;
use super::tools::ToolExecutionResult;
use crate::entries::CompactionSummary;
use crate::session::SessionResult;
use crate::tasks::TaskRuntimeBackend;
use crate::types::DocumentSource;
use crate::types::{ConversationId, DocumentReader, EntryDraft, EntryId, EntryRecord, TaskId};

pub type HookResult<T> = SessionResult<Option<T>>;

pub type HookFuture<T> = BoxFuture<'static, HookResult<T>>;

pub type HookDone = BoxFuture<'static, SessionResult<()>>;

#[derive(Clone)]
pub struct HookApi {
  backend: Arc<dyn TaskRuntimeBackend>,
}

impl HookApi {
  #[must_use]
  pub fn new(backend: Arc<dyn TaskRuntimeBackend>) -> Self {
    Self { backend }
  }

  #[must_use]
  pub fn task_id(&self) -> TaskId {
    self.backend.task_id()
  }

  #[must_use]
  pub fn conversation_id(&self) -> ConversationId {
    self.backend.conversation_id()
  }

  #[must_use]
  pub fn memo<T: DeserializeOwned + Send + 'static>(
    &self,
    name: &str,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<T>>> {
    let memo = self.backend.memo(name, cx);
    async move { memo.await?.map(|value| Ok(from_json(&value)?)).transpose() }.boxed()
  }

  #[must_use]
  pub fn memo_or<T: Serialize + DeserializeOwned + Send + 'static>(
    &self,
    name: &str,
    candidate: &T,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<T>> {
    let candidate = match to_json(candidate) {
      Ok(candidate) => candidate,
      Err(error) => return futures::future::ready(Err(error.into())).boxed(),
    };
    let memo = self.backend.memo_or_store(name, candidate, cx);
    async move { Ok(from_json(&memo.await?)?) }.boxed()
  }
}

impl fmt::Debug for HookApi {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("HookApi")
      .field("task_id", &self.task_id())
      .field("conversation_id", &self.conversation_id())
      .finish()
  }
}

impl DocumentSource for HookApi {
  type Source = dyn DocumentReader;

  fn documents(&self) -> &Self::Source {
    self.backend.as_ref()
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RequestMessages {
  pub messages: Vec<Arc<Message>>,
  pub force_tool: Option<ForcedTool>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct YieldContinuation {
  pub r#continue: UserInput,
  pub origin: InputOrigin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaceQueued;

pub type BeforePrepareHook =
  Arc<dyn Fn(&HookApi, &Context) -> HookFuture<PlaceQueued> + Send + Sync>;
pub type BeforeRequestHook =
  Arc<dyn Fn(&RequestMessages, &HookApi, &Context) -> HookFuture<RequestMessages> + Send + Sync>;

pub struct ResponseMonitor {
  pub interrupt: Option<InterruptResponse>,
  pub complete: Option<ReviewResponse>,
  pub review: Option<ReviewResponse>,
}

pub type InterruptResponse =
  Box<dyn FnMut(&AssistantMessageEvent) -> HookResult<EntryDraft> + Send + Sync>;
pub type ReviewResponse = Box<dyn Fn(&AssistantMessage) -> HookFuture<EntryDraft> + Send + Sync>;

pub type MonitorResponseHook =
  Arc<dyn Fn(Option<&EntryRecord>, &Context) -> HookFuture<ResponseMonitor> + Send + Sync>;

pub type AfterResponseHook =
  Arc<dyn Fn(&AssistantMessage, &HookApi, &Context) -> HookDone + Send + Sync>;
pub type OnYieldHook =
  Arc<dyn Fn(&AssistantMessage, &HookApi, &Context) -> HookFuture<YieldContinuation> + Send + Sync>;
pub type OnTruncatedHook =
  Arc<dyn Fn(&str, &HookApi, &Context) -> HookFuture<EntryDraft> + Send + Sync>;
pub type AfterToolsHook =
  Arc<dyn Fn(EntryId, &[EntryId], &HookApi, &Context) -> HookDone + Send + Sync>;
pub type PendingWorkHook =
  Arc<dyn Fn(&HookApi, &Context) -> BoxFuture<'static, SessionResult<bool>> + Send + Sync>;
pub type VisibleRepliesHook =
  Arc<dyn Fn(&HookApi, &Context) -> BoxFuture<'static, SessionResult<bool>> + Send + Sync>;

#[derive(Clone, Default)]
pub struct GenerationHooks {
  pub before_prepare: Option<BeforePrepareHook>,
  pub before_request: Option<BeforeRequestHook>,
  pub monitor_response: Option<MonitorResponseHook>,
  pub after_response: Option<AfterResponseHook>,
  pub on_yield: Option<OnYieldHook>,
  pub on_truncated: Option<OnTruncatedHook>,
  pub after_tools: Option<AfterToolsHook>,
  pub pending_work: Option<PendingWorkHook>,
  pub visible_replies: Option<VisibleRepliesHook>,
}

impl fmt::Debug for GenerationHooks {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("GenerationHooks")
      .field("before_prepare", &self.before_prepare.is_some())
      .field("before_request", &self.before_request.is_some())
      .field("monitor_response", &self.monitor_response.is_some())
      .field("after_response", &self.after_response.is_some())
      .field("on_yield", &self.on_yield.is_some())
      .field("on_truncated", &self.on_truncated.is_some())
      .field("after_tools", &self.after_tools.is_some())
      .field("pending_work", &self.pending_work.is_some())
      .field("visible_replies", &self.visible_replies.is_some())
      .finish()
  }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BeforeToolDecision {
  pub arguments: Option<PiJsonObject>,
  pub block: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallParent {
  pub task_id: TaskId,
  pub call_id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolHookCall {
  pub call: ToolCall,
  pub parent: Option<ToolCallParent>,
}

impl std::ops::Deref for ToolHookCall {
  type Target = ToolCall;

  fn deref(&self) -> &ToolCall {
    &self.call
  }
}

pub type BeforeToolHook =
  Arc<dyn Fn(&ToolHookCall, &HookApi, &Context) -> HookFuture<BeforeToolDecision> + Send + Sync>;
pub type AfterToolHook = Arc<
  dyn Fn(&ToolHookCall, &ToolExecutionResult, &HookApi, &Context) -> HookFuture<ToolExecutionResult>
    + Send
    + Sync,
>;

#[derive(Clone, Default)]
pub struct ToolHooks {
  pub before_tool: Option<BeforeToolHook>,
  pub after_tool: Option<AfterToolHook>,
}

impl fmt::Debug for ToolHooks {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("ToolHooks")
      .field("before_tool", &self.before_tool.is_some())
      .field("after_tool", &self.after_tool.is_some())
      .finish()
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompactionRequest {
  pub reason: CompactionReason,
  pub entries: Vec<EntryRecord>,
  pub messages: Vec<Message>,
  pub first_kept: EntryId,
  pub instructions: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompactionDecision {
  Decline,
  Summary(String),
  Rendered {
    text: String,
    summary: CompactionSummary,
  },
}

pub type BeforeCompactHook = Arc<
  dyn Fn(&CompactionRequest, &HookApi, &Context) -> HookFuture<CompactionDecision> + Send + Sync,
>;

#[derive(Clone, Default)]
pub struct CompactionHooks {
  pub before_compact: Option<BeforeCompactHook>,
}

impl fmt::Debug for CompactionHooks {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("CompactionHooks")
      .field("before_compact", &self.before_compact.is_some())
      .finish()
  }
}
