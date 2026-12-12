//! Harness types (`harness/types.ts`).
//!
//! TS interfaces that other parts of the harness implement (`Submission`,
//! `ConversationHandle`, `ToolExecutionApi`, `RegistryReader`, the settings
//! source) are object-safe traits used as `Arc<dyn Trait>`. Thrown values
//! are [`SessionError`](crate::session::SessionError)s.

mod agent;
mod conversation;
mod data;
mod extension;
mod hooks;
mod registry;
mod settings;
mod tools;

pub use agent::{
    Agent, AgentChange, AgentState, EnvTarget, ExtensionSelection, ExtensionsChange, FieldChange,
    ModelRef, ToolFilter, ToolsChange,
};
pub use conversation::{
    CompactionResult, ContextOptions, ContextView, ConversationAbortOptions,
    ConversationCreateOptions, ConversationHandle, ConversationInit, HarnessInspection, InputEntry,
    InputSubmissionDraft, SchedulingState, SettledSubmissionRecord, Submission, SubmissionAbort,
    SubmissionDraft, TaskBlockedReason, TaskInspection, TaskInspectionState, UserInput, WhenBusy,
    WriteSubmissionDraft,
};
pub use data::{
    CompactionReason, LineSpan, OmittedAt, OmittedOutput, ToolDiagnostic, ToolDiagnosticSeverity,
};
pub use extension::{
    Extension, HookHandlers, HookRegistration, PromptInput, PromptSection, SectionRender,
    SectionWrapper, ToolWrapper, Wrap,
};
pub use hooks::{
    AfterResponseHook, AfterToolHook, AfterToolsHook, BeforeCompactHook, BeforePrepareHook,
    BeforeRequestHook, BeforeToolDecision, BeforeToolHook, CompactionDecision, CompactionHooks,
    CompactionRequest, GenerationHooks, HookApi, HookDone, HookFuture, HookResult,
    InterruptResponse, MonitorResponseHook, OnTruncatedHook, OnYieldHook, PendingWorkHook,
    PlaceQueued, RequestMessages, ResponseMonitor, ReviewResponse, ToolCallParent, ToolHookCall,
    ToolHooks, YieldContinuation,
};
pub(crate) use registry::BuiltinTasks;
pub use registry::{InstalledSection, InstalledTool, RegistryReader, RegistrySnapshot};
pub use settings::{
    default_max_request_ms, BackgroundMargin, Clock, CompactionPolicy, ConversationCreated,
    ConversationRetryPolicy, ConversationStreamOptions, EnvFactory, ForcedTool, HarnessOptions,
    HarnessSettings, HarnessSettingsSource, LiveSettings, LostRequestCost, PartialCompactionPolicy,
    PartialProgressPolicy, PartialRetryPolicy, ProgressPolicy, QueueMode, ReportFn, Settings,
    ThresholdTokens, ToolExecutionMode, DEFAULT_MAX_REQUEST_MS,
};
pub use tools::{
    ExecuteToolOptions, InvocationTaskOptions, NestedToolExecutionResult, OutputRetain,
    PrepareArguments, RetainedOutput, ToolCaller, ToolCommitChange, ToolControl, ToolExecute,
    ToolExecutionApi, ToolExecutionApiExt, ToolExecutionResult, ToolLook, ToolOutputChunk,
    ToolProbe, ToolRegistration, ToolReplay,
};
