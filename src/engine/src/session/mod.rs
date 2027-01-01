pub mod admission;
mod admission_gate;
pub mod agent_log;
pub mod context;
pub mod cvar_agent;
pub(crate) mod deps;
pub mod memory;
pub(crate) mod models;
pub mod observe;
pub(crate) mod open;
pub mod pending;
mod prompt;
pub mod prompts;
mod registry;
mod retry_outcome;
pub mod sdk;
pub(crate) mod service_task;
pub(crate) mod session_commands;
pub(crate) mod settings;
pub(crate) mod slash_command_args;
pub mod state_list;
mod state_tree;
pub mod submission;

pub use admission_gate::AdmissionStateSink;
pub use deps::{
  EditorPermissionSink, HarnessCell, HostCall, HostCallHandler, HostDeps, HostRequestRegistry,
  JobSettledSink, LateAgentMessageSink, ModelRequest, OpenedSession, ParentLink, PromptConfig,
  ServiceStart, ServiceStop, SessionConfig, SessionHost, SessionRole, SessionShape, SessionStorage,
  StoredWork, SummaryDeltaSink,
};
pub use models::accounts::AccountBook;
pub use models::fallback;
pub use models::provider::{AccountSwitch, ModelMove, ProviderRuntime, ProviderWireEvent};
pub use models::{
  compose_models_json, create_models, join_refreshed_models, resolve_session_model, ModelsError,
  ResolvedModel, SavedSetting, SessionModels, Substitution, ThinkingRequest,
  DEFAULT_MODEL_NOTICE_CUSTOM_TYPE, MODEL_BACKUP_SWITCH_CUSTOM_TYPE,
};
pub use open::{open_session, session_artifact_dir_for_log, EukheSession, OpenError};
pub use prompt::{
  root_prompt_tools, CLOSING_KEYS, PROMPT_EXTENSION, SECTION_KEYS, SHARED_SECTIONS,
};
pub use registry::create_eukhe_registry;
pub use session_commands::{
  classify_prompt_command, classify_removed_command, classify_session_command,
  commit_session_command_echo, commit_session_command_failure, execute_removed_command,
  execute_session_command, PromptCommand, RemovedCommand, RemovedCommandName, SessionCommand,
  SessionCommandError, SessionCommandName, SessionCommandOutcome,
};
pub use settings::{
  carried_thinking_level, default_thinking_level, harness_settings, EukheSettings,
};
pub use state_tree::{LiveStateTree, TreeCursor};
