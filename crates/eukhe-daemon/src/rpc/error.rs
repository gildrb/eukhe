use std::path::PathBuf;

use eukhe_ai::utils::diagnostics::Thrown;
use eukhe_chord::json::JsonError;
use eukhe_core::durable::cvar_agent::CvarLineError;
use eukhe_core::durable::{ForkError, SessionCommandError};
use eukhe_durable::session::SessionError;

use super::session::RpcEngineError;
use crate::compaction::durable::ManualCompactionError;
use crate::error_chain::ErrorChain;

pub(crate) const THINKING_LEVELS: &[&str] =
  &["off", "minimal", "low", "medium", "high", "xhigh", "max"];

const PROMPT_WHILE_BUSY: &str =
    "Agent is already processing. Specify streamingBehavior ('steer' or 'followUp') to queue the message.";

const COMPACTION_CANCELLED: &str = "Compaction cancelled";

const BASH_BACKEND_GAP: &str = "Bash execution requires the session bash executor, which is not linked into the in-process RPC transport yet; the daemon-attached RPC transport serves it";

#[derive(Debug, thiserror::Error)]
pub(crate) enum DocReadError {
  #[error(transparent)]
  Session(#[from] SessionError),
  #[error(transparent)]
  Decode(#[from] JsonError),
}

#[derive(Debug, thiserror::Error)]
pub enum RpcSessionError {
  #[error("A signal exit is in progress")]
  SignalExitInProgress,
  #[error(transparent)]
  Engine(#[from] RpcEngineError),
  #[error(transparent)]
  Session(#[from] SessionError),
}

#[derive(Debug, thiserror::Error)]
pub enum RpcModeError {
  #[error("{0}")]
  Start(#[source] RpcSessionError),
  #[error("{}", ErrorChain(.0))]
  Seed(#[source] SessionError),
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum RpcCommandError {
  #[error("{command} requires {field}")]
  MissingField {
    command: String,
    field: &'static str,
  },
  #[error("Invalid thinking level: expected a string")]
  ThinkingLevelNotString,
  #[error("Invalid thinking level \"{level}\". Valid values: {}", THINKING_LEVELS.join(", "))]
  UnknownThinkingLevel { level: String },
  #[error("Invalid queue mode \"{mode}\". Valid values: all, one-at-a-time")]
  UnknownQueueMode { mode: String },
  #[error("Model not found: {provider}/{model_id}")]
  ModelNotFound { provider: String, model_id: String },
  #[error("{PROMPT_WHILE_BUSY}")]
  PromptWhileBusy {
    #[source]
    source: SessionError,
  },
  #[error(transparent)]
  SessionCommand(#[from] SessionCommandError),
  #[error("{message}")]
  CompactionFailed { message: String },
  #[error("{}", reason.as_deref().unwrap_or(COMPACTION_CANCELLED))]
  CompactionAborted { reason: Option<String> },
  #[error("{reason}")]
  CompactionOrphaned { reason: String },
  #[error(transparent)]
  Compaction(#[from] ManualCompactionError),
  #[error("{source:#}")]
  Refine {
    #[source]
    source: anyhow::Error,
  },
  #[error("{source:#}")]
  Settings {
    #[source]
    source: anyhow::Error,
  },
  #[error("{source:#}")]
  Export {
    #[source]
    source: anyhow::Error,
  },
  #[error("Cron jobs require daemon mode")]
  CronRequiresDaemon,
  #[error("Heartbeats require daemon mode")]
  HeartbeatsRequireDaemon,
  #[error("Agent messaging requires daemon mode")]
  AgentMessagingRequiresDaemon,
  #[error("{BASH_BACKEND_GAP}")]
  BashBackendGap,
  #[error("Unknown active session: {id}")]
  UnknownActiveSession { id: String },
  #[error("Unknown command: {command}")]
  UnknownCommand { command: String },
  #[error("Invalid entry ID for forking")]
  InvalidForkEntry,
  #[error("Cannot clone session: no current entry selected")]
  CloneWithoutEntries,
  #[error("Session storage {} has no parent", dir.display())]
  StorageWithoutParent { dir: PathBuf },
  #[error("Session name cannot be empty")]
  EmptySessionName,
  #[error("Cannot export an in-memory session")]
  ExportInMemory,
  #[error(transparent)]
  Models(Thrown),
  #[error(transparent)]
  Cvar(#[from] CvarLineError),
  #[error(transparent)]
  Fork(#[from] ForkError),
  #[error(transparent)]
  Serialize(#[from] serde_json::Error),
  #[error(transparent)]
  DocRead(#[from] DocReadError),
  #[error(transparent)]
  Lifecycle(#[from] RpcSessionError),
  #[error(transparent)]
  Session(#[from] SessionError),
  #[error(transparent)]
  Budget(#[from] eukhe_core::durable::budget::BudgetError),
  #[error(transparent)]
  Run(#[from] eukhe_core::durable::budget::RunError),
  #[error(transparent)]
  Message(#[from] eukhe_core::durable::budget::MessageError),
  #[error(transparent)]
  Undo(#[from] eukhe_core::undo::UndoError),
  #[error("the budget ledger call did not finish: {0}")]
  BudgetTask(#[from] tokio::task::JoinError),
}

impl RpcCommandError {
  pub(crate) fn missing(command: &str, field: &'static str) -> Self {
    Self::MissingField {
      command: command.to_string(),
      field,
    }
  }
}
