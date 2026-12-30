mod plan;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eukhe_ai::models::{create_models, CreateModelsOptions};
use eukhe_chord::context::{without_abort_signal, Context};
use eukhe_chord::json::JsonError;
use eukhe_durable::entries::ASSISTANT_ENTRY;
use eukhe_durable::errors::StorageError;
use eukhe_durable::harness::registry::create_registry;
use eukhe_durable::harness::types::{AgentChange, FieldChange, HarnessOptions, ModelRef};
use eukhe_durable::harness::usage::{record_usage, UsageBucket};
use eukhe_durable::harness::{Harness, RootOptions};
use eukhe_durable::session::{SessionError, SessionResult, Tx};
use eukhe_durable::storage::jsonl::{open_native_jsonl_storage, JsonlStorageOptions};
use eukhe_durable::types::{ConversationId, EntryHead, EntryId};
use eukhe_types::access::PRIVATE_DIR_MODE;
use eukhe_types::pi_ai::{Message, ModelThinkingLevel};
use futures::FutureExt;

use self::plan::{plan_import, ImportPlan, PlannedHead};
use crate::storage::staging::{lock_staging, publish, staging_dir, PublishError, StagingKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
  pub session_id: String,
  pub name: Option<String>,
  pub cwd: String,
  pub model: Option<ModelRef>,
  pub thinking_level: Option<ModelThinkingLevel>,
  pub leaf_id: Option<String>,
  pub entries: usize,
  pub skipped_rows: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
  #[error("{action} {}: {source}", path.display())]
  Io {
    action: &'static str,
    path: PathBuf,
    #[source]
    source: std::io::Error,
  },
  #[error("legacy session has no session header")]
  MissingHeader,
  #[error("durable storage {} already exists", path.display())]
  AlreadyExists { path: PathBuf },
  #[error("storage directory {} has no parent directory or is not UTF-8", path.display())]
  StorageDir { path: PathBuf },
  #[error("unknown thinking level {level:?} in legacy session")]
  ThinkingLevel { level: String },
  #[error("legacy entry {entry_id:?} does not convert: {source}")]
  Convert {
    entry_id: String,
    #[source]
    source: serde_json::Error,
  },
  #[error(transparent)]
  Json(#[from] JsonError),
  #[error(transparent)]
  Storage(#[from] StorageError),
  #[error(transparent)]
  Session(#[from] SessionError),
}

/// # Errors
pub async fn import_legacy_session(
  legacy: &Path,
  storage_dir: &Path,
  cx: &Context,
) -> Result<ImportReport, ImportError> {
  import_for_project(legacy, storage_dir, None, cx).await
}

pub(super) async fn import_for_project(
  legacy: &Path,
  storage_dir: &Path,
  project: Option<&Path>,
  cx: &Context,
) -> Result<ImportReport, ImportError> {
  let bytes = tokio::fs::read(legacy)
    .await
    .map_err(io("read legacy session", legacy))?;
  let content = legacy_text(&bytes).map_err(|error| ImportError::Io {
    action: "decode legacy session",
    path: legacy.to_owned(),
    source: std::io::Error::new(std::io::ErrorKind::InvalidData, error),
  })?;
  let mut plan = plan_import(content)?;
  if let Some(project) = project {
    super::recovery::check_project(&plan.cwd, project).await?;
  }
  if !super::recovery::can_import(legacy, storage_dir).map_err(io("inspect", storage_dir))? {
    return Err(ImportError::AlreadyExists {
      path: storage_dir.to_owned(),
    });
  }
  let Some((parent, staging)) = staging_dir(storage_dir, StagingKind::Import) else {
    return Err(::core::convert::Into::into(ImportError::StorageDir {
      path: storage_dir.to_owned(),
    }));
  };
  tokio::fs::DirBuilder::new()
    .recursive(true)
    .mode(PRIVATE_DIR_MODE)
    .create(&parent)
    .await
    .map_err(io("create", &parent))?;
  let _lock = lock_staging(&staging).map_err(io("lock staging directory", &staging))?;
  tokio::fs::DirBuilder::new()
    .mode(PRIVATE_DIR_MODE)
    .create(&staging)
    .await
    .map_err(io("create staging directory", &staging))?;
  let report = report(&mut plan);
  let written = match write_storage(&staging, plan, cx).await {
    Ok(()) => publish(&staging, storage_dir, &parent)
      .await
      .map_err(|error| match error {
        PublishError::TargetExists => ImportError::AlreadyExists {
          path: storage_dir.to_owned(),
        },
        PublishError::Step {
          action,
          path,
          source,
        } => ImportError::Io {
          action,
          path,
          source,
        },
      }),
    Err(error) => Err(error),
  };
  if let Err(error) = written {
    crate::storage::staging::remove_failed_staging(&staging, "session import").await;
    return Err(error);
  }
  Ok(report)
}

fn io<'a>(action: &'static str, path: &'a Path) -> impl FnOnce(std::io::Error) -> ImportError + 'a {
  move |source| ImportError::Io {
    action,
    path: path.to_owned(),
    source,
  }
}

fn legacy_text(bytes: &[u8]) -> Result<&str, std::str::Utf8Error> {
  let error = match std::str::from_utf8(bytes) {
    Ok(text) => return Ok(text),
    Err(error) => error,
  };
  let complete = bytes
    .iter()
    .rposition(|&byte| byte == b'\n')
    .map_or(0, |index| index + 1);
  if error.valid_up_to() < complete {
    return Err(error);
  }
  std::str::from_utf8(&bytes[..complete])
}

fn report(plan: &mut ImportPlan) -> ImportReport {
  ImportReport {
    session_id: plan.session_id.clone(),
    name: plan.name.take(),
    cwd: plan.cwd.clone(),
    model: plan.model.clone(),
    thinking_level: plan.thinking_level,
    leaf_id: plan.leaf_id.clone(),
    entries: plan.entries.len(),
    skipped_rows: plan.skipped_rows,
  }
}

async fn write_storage(
  directory: &Path,
  plan: ImportPlan,
  cx: &Context,
) -> Result<(), ImportError> {
  let Some(directory) = directory.to_str() else {
    return Err(::core::convert::Into::into(ImportError::StorageDir {
      path: directory.to_owned(),
    }));
  };
  let storage = open_native_jsonl_storage(
    directory,
    cx,
    JsonlStorageOptions {
      fsync: true,
      ..JsonlStorageOptions::default()
    },
  )
  .await?;
  let harness = Harness::open(Arc::new(storage), harness_options(), cx).await?;
  let agent = AgentChange {
    model: plan
      .model
      .clone()
      .map_or(FieldChange::Keep, FieldChange::Set),
    thinking_level: plan
      .thinking_level
      .map_or(FieldChange::Keep, FieldChange::Set),
    cwd: FieldChange::Set(plan.cwd.clone()),
    ..AgentChange::default()
  };
  let created = harness
    .root(
      RootOptions {
        agent: Some(agent),
        init: Some(Box::new(move |tx, id| append_plan(tx, id, plan).boxed())),
      },
      cx,
    )
    .await;
  let closed = harness.close(&without_abort_signal(cx)).await;
  created?;
  closed?;
  Ok(())
}

fn harness_options() -> HarnessOptions {
  HarnessOptions::new(
    create_models(CreateModelsOptions::default()),
    Arc::new(create_registry()),
  )
}

async fn append_plan(
  tx: Tx,
  conversation_id: ConversationId,
  plan: ImportPlan,
) -> SessionResult<()> {
  let mut appended: Vec<EntryId> = Vec::with_capacity(plan.entries.len());
  for planned in plan.entries {
    let mut draft = planned.draft;
    draft.head = match planned.head {
      PlannedHead::None => None,
      PlannedHead::SelfEntry => Some(EntryHead::SelfEntry),
      PlannedHead::Planned(index) => Some(EntryHead::Entry(appended[index])),
    };
    let answer = draft
      .model
      .as_deref()
      .and_then(<[Message]>::first)
      .and_then(Message::as_assistant)
      .filter(|_| draft.kind == ASSISTANT_ENTRY.kind())
      .map(|message| {
        (
          format!("{}/{}", message.provider, message.model),
          message.usage,
        )
      });
    appended.push(tx.append_entry(conversation_id, draft).await?.id);
    if let Some((key, usage)) = answer {
      record_usage(&tx, conversation_id, UsageBucket::Models, &key, &usage).await?;
    }
  }
  Ok(())
}
