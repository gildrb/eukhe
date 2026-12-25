#[cfg(test)]
mod tests;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eukhe_ai::models::{create_models, CreateModelsOptions};
use eukhe_chord::context::{without_abort_signal, Context};
use eukhe_chord::json::JsonValue;
use eukhe_durable::errors::StorageError;
use eukhe_durable::harness::agent::AGENT_DOC;
use eukhe_durable::harness::json::assign_json;
use eukhe_durable::harness::registry::create_registry;
use eukhe_durable::harness::types::{
  AgentChange, ConversationCreateOptions, FieldChange, HarnessOptions,
};
use eukhe_durable::harness::{Conversation, ConversationEntryQuery, Harness};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::storage::jsonl::{open_native_jsonl_storage, JsonlStorageOptions};
use eukhe_durable::types::{ConversationId, ConversationOwnership, EntryId};
use eukhe_types::platform::access::{PRIVATE_DIR_MODE, PRIVATE_FILE_MODE};
use futures::FutureExt;

use super::discovery::SessionLocation;
use super::import::{import_legacy_session, ImportError};
use super::main_conversation::{main_conversation, set_main_conversation};
use super::staging::{lock_staging, publish, staging_dir, PublishError, StagingKind};
use crate::session::manager::read_session_header;

const MAIN_FILE: &str = "main.jsonl";

const COPY_ATTEMPTS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForkPoint {
  Latest,
  Entry(EntryId),
  Start,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForkedSession {
  pub dir: PathBuf,
  pub main: ConversationId,
}

#[derive(Debug, thiserror::Error)]
pub enum ForkError {
  #[error("Cannot fork: source session not found: {}", path.display())]
  MissingSource { path: PathBuf },
  #[error("Cannot fork: source session file is not a regular file: {}", path.display())]
  NotRegularFile { path: PathBuf },
  #[error("Cannot fork: source session file is empty or invalid: {}", path.display())]
  InvalidSource { path: PathBuf },
  #[error("fork target {} already exists", path.display())]
  TargetExists { path: PathBuf },
  #[error("fork target {} has no parent directory or is not UTF-8", path.display())]
  TargetDir { path: PathBuf },
  #[error("{action} {}: {source}", path.display())]
  Io {
    action: &'static str,
    path: PathBuf,
    #[source]
    source: std::io::Error,
  },
  #[error(
        "Cannot fork: source session {} kept committing through {attempts} copy attempts",
        path.display()
    )]
  SourceBusy { path: PathBuf, attempts: usize },
  #[error("failed to import legacy session {}: {source}", path.display())]
  Import {
    path: PathBuf,
    #[source]
    source: ImportError,
  },
  #[error(transparent)]
  Storage(#[from] StorageError),
  #[error(transparent)]
  Session(#[from] SessionError),
}

/// # Errors
pub async fn fork_session(
  source: &SessionLocation,
  at: ForkPoint,
  cwd: Option<&Path>,
  new_dir: &Path,
  cx: &Context,
) -> Result<ForkedSession, ForkError> {
  fork_into(source, None, at, cwd, new_dir, cx).await
}

/// # Errors
pub async fn fork_session_conversation(
  source: &SessionLocation,
  conversation: ConversationId,
  at: ForkPoint,
  cwd: Option<&Path>,
  new_dir: &Path,
  cx: &Context,
) -> Result<ForkedSession, ForkError> {
  fork_into(source, Some(conversation), at, cwd, new_dir, cx).await
}

async fn fork_into(
  source: &SessionLocation,
  conversation: Option<ConversationId>,
  at: ForkPoint,
  cwd: Option<&Path>,
  new_dir: &Path,
  cx: &Context,
) -> Result<ForkedSession, ForkError> {
  let exists = tokio::fs::try_exists(new_dir)
    .await
    .map_err(io("inspect", new_dir))?;
  if exists {
    return Err(ForkError::TargetExists {
      path: new_dir.to_owned(),
    });
  }
  let Some((parent, staging)) = staging_dir(new_dir, StagingKind::Fork) else {
    return Err(::core::convert::Into::into(ForkError::TargetDir {
      path: new_dir.to_owned(),
    }));
  };
  tokio::fs::DirBuilder::new()
    .recursive(true)
    .mode(PRIVATE_DIR_MODE)
    .create(&parent)
    .await
    .map_err(io("create", &parent))?;
  let _lock = lock_staging(&staging).map_err(io("lock staging directory", &staging))?;
  let forked = async {
    populate(source, &staging, cx).await?;
    let main = fork_storage(&staging, conversation, at, cwd, cx).await?;
    publish(&staging, new_dir, &parent)
      .await
      .map_err(|error| match error {
        PublishError::TargetExists => ForkError::TargetExists {
          path: new_dir.to_owned(),
        },
        PublishError::Step {
          action,
          path,
          source,
        } => ForkError::Io {
          action,
          path,
          source,
        },
      })?;
    Ok(main)
  }
  .await;
  match forked {
    Ok(main) => Ok(ForkedSession {
      dir: new_dir.to_owned(),
      main,
    }),
    Err(error) => {
      super::staging::remove_failed_staging(&staging, "fork").await;
      Err(error)
    }
  }
}

/// # Errors
pub async fn fork_main_conversation(
  harness: &Harness,
  main: &Conversation,
  at: ForkPoint,
  cwd: Option<&Path>,
  cx: &Context,
) -> SessionResult<Conversation> {
  let cwd = cwd.map(|cwd| cwd.to_string_lossy().into_owned());
  let entry = match at {
    ForkPoint::Entry(entry) => Some(entry),
    ForkPoint::Latest => main
      .entries(ConversationEntryQuery::default(), 1, None, cx)
      .await?
      .items
      .first()
      .map(|entry| entry.id),
    ForkPoint::Start => None,
  };
  if let Some(entry) = entry {
    let mut options = ConversationCreateOptions::new(ConversationOwnership::Ownerless);
    options.agent = cwd.map(|cwd| AgentChange {
      cwd: FieldChange::Set(cwd),
      ..AgentChange::default()
    });
    options.init = Some(Box::new(|tx, id| {
      async move { set_main_conversation(&tx, id).await }.boxed()
    }));
    return main.fork(entry, options, cx).await;
  }
  let agent = harness.snapshot(&AGENT_DOC, main.id(), cx).await?;
  let mut options = ConversationCreateOptions::new(ConversationOwnership::Ownerless);
  options.init = Some(Box::new(move |tx, id| {
    async move {
      let draft = tx.doc(&AGENT_DOC, id).await?;
      for (key, value) in agent.as_ref().into_iter().flat_map(|agent| agent.iter()) {
        assign_json(&draft, key, value)?;
      }
      if let Some(cwd) = cwd {
        assign_json(&draft, "cwd", &JsonValue::from(cwd))?;
      }
      set_main_conversation(&tx, id).await
    }
    .boxed()
  }));
  harness.create_conversation(options, cx).await
}

async fn populate(source: &SessionLocation, staging: &Path, cx: &Context) -> Result<(), ForkError> {
  let storage_dir = source.storage_dir();
  if is_storage(&storage_dir).await {
    return copy_storage(&storage_dir, staging).await;
  }
  let file = match source {
    SessionLocation::Durable(dir) => {
      return Err(ForkError::MissingSource { path: dir.clone() });
    }
    SessionLocation::Legacy(file) => file,
  };
  match tokio::fs::metadata(file).await {
    Ok(metadata) if metadata.is_file() => {}
    Ok(_) => return Err(ForkError::NotRegularFile { path: file.clone() }),
    Err(_) => return Err(ForkError::InvalidSource { path: file.clone() }),
  }
  let header = {
    let path = file.clone();
    tokio::task::spawn_blocking(move || read_session_header(&path))
      .await
      .map_err(|join| ForkError::Io {
        action: "read",
        path: file.clone(),
        source: std::io::Error::other(join),
      })?
  };
  if header.is_none() {
    return Err(ForkError::InvalidSource { path: file.clone() });
  }
  match import_legacy_session(file, staging, cx).await {
    Ok(_) => Ok(()),
    Err(ImportError::MissingHeader) => Err(ForkError::InvalidSource { path: file.clone() }),
    Err(source) => Err(ForkError::Import {
      path: file.clone(),
      source,
    }),
  }
}

async fn is_storage(dir: &Path) -> bool {
  tokio::fs::metadata(dir.join(MAIN_FILE))
    .await
    .is_ok_and(|metadata| metadata.is_file())
}

async fn copy_storage(source: &Path, target: &Path) -> Result<(), ForkError> {
  for _ in 0..COPY_ATTEMPTS {
    let published = copy_without_main(source, target).await?;
    match finish_copy(source, target, published).await? {
      Snapshot::Consistent => return Ok(()),
      Snapshot::Torn => tokio::fs::remove_dir_all(target)
        .await
        .map_err(io("remove torn copy", target))?,
    }
  }
  Err(ForkError::SourceBusy {
    path: source.to_owned(),
    attempts: COPY_ATTEMPTS,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Snapshot {
  Consistent,
  Torn,
}

async fn copy_without_main(source: &Path, target: &Path) -> Result<u64, ForkError> {
  tokio::fs::DirBuilder::new()
    .mode(PRIVATE_DIR_MODE)
    .create(target)
    .await
    .map_err(io("create staging directory", target))?;
  let main = source.join(MAIN_FILE);
  let published = tokio::fs::metadata(&main)
    .await
    .map_err(io("inspect", &main))?
    .len();
  copy_dir_contents(source, target, Some(MAIN_FILE)).await?;
  Ok(published)
}

async fn finish_copy(source: &Path, target: &Path, published: u64) -> Result<Snapshot, ForkError> {
  let main = source.join(MAIN_FILE);
  let copy = target.join(MAIN_FILE);
  let copied = tokio::fs::copy(&main, &copy)
    .await
    .map_err(io("copy", &main))?;
  tokio::fs::set_permissions(&copy, std::fs::Permissions::from_mode(PRIVATE_FILE_MODE))
    .await
    .map_err(io("restrict", &copy))?;
  Ok(if copied == published {
    Snapshot::Consistent
  } else {
    Snapshot::Torn
  })
}

async fn copy_dir_contents(
  source: &Path,
  target: &Path,
  skip: Option<&str>,
) -> Result<(), ForkError> {
  let mut pending = vec![(source.to_owned(), target.to_owned(), skip)];
  while let Some((from, to, skip)) = pending.pop() {
    let mut entries = tokio::fs::read_dir(&from)
      .await
      .map_err(io("read directory", &from))?;
    while let Some(entry) = entries
      .next_entry()
      .await
      .map_err(io("read directory", &from))?
    {
      let name = entry.file_name();
      if skip.is_some_and(|skip| name == skip) {
        continue;
      }
      let path = entry.path();
      let destination = to.join(&name);
      let file_type = entry.file_type().await.map_err(io("inspect", &path))?;
      if file_type.is_dir() {
        tokio::fs::DirBuilder::new()
          .mode(PRIVATE_DIR_MODE)
          .create(&destination)
          .await
          .map_err(io("create", &destination))?;
        pending.push((path, destination, None));
      } else {
        tokio::fs::copy(&path, &destination)
          .await
          .map_err(io("copy", &path))?;
        tokio::fs::set_permissions(
          &destination,
          std::fs::Permissions::from_mode(PRIVATE_FILE_MODE),
        )
        .await
        .map_err(io("restrict", &destination))?;
      }
    }
  }
  Ok(())
}

async fn fork_storage(
  dir: &Path,
  conversation: Option<ConversationId>,
  at: ForkPoint,
  cwd: Option<&Path>,
  cx: &Context,
) -> Result<ConversationId, ForkError> {
  let Some(directory) = dir.to_str() else {
    return Err(::core::convert::Into::into(ForkError::TargetDir {
      path: dir.to_owned(),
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
  let forked = async {
    let source = if let Some(id) = conversation {
      harness
        .conversation(id, cx)
        .await?
        .ok_or_else(|| SessionError::error(format!("Conversation {id} does not exist")))?
    } else {
      main_conversation(&harness, cx).await?
    };
    fork_main_conversation(&harness, &source, at, cwd, cx).await
  }
  .await;
  let closed = harness.close(&without_abort_signal(cx)).await;
  let fork = forked?;
  closed?;
  Ok(fork.id())
}

fn harness_options() -> HarnessOptions {
  HarnessOptions::new(
    create_models(CreateModelsOptions::default()),
    Arc::new(create_registry()),
  )
}

fn io<'a>(action: &'static str, path: &'a Path) -> impl FnOnce(std::io::Error) -> ForkError + 'a {
  move |source| ForkError::Io {
    action,
    path: path.to_owned(),
    source,
  }
}
