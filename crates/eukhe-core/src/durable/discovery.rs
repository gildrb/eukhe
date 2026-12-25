mod read_only;
#[cfg(test)]
pub(super) mod tests;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use eukhe_chord::context::Context;
use eukhe_chord::json::{from_json, JsonValue};
use eukhe_durable::documents::DocToken;
use eukhe_durable::errors::StorageError;
use eukhe_durable::harness::agent::AGENT_DOC;
use eukhe_durable::harness::types::AgentState;
use eukhe_durable::session::{Session, SessionError, SessionResult};
use eukhe_durable::types::{
  ConversationId, EntryQuery, EntryRecord, Storage, ROOT_CONVERSATION_ID,
};
use futures::StreamExt;

use super::main_conversation::SESSION_DOC;
use super::staging::rule::{self, Form, Obs, Pick, Seen};
use crate::session::discovery::{
  looks_like_session_path, match_saved_session, session_cwd_matches, SavedSessionMatch,
  SessionSelectorError,
};
use crate::session::manager::read_session_header;

const MAIN_FILE: &str = "main.jsonl";
const LEGACY_EXTENSION: &str = "jsonl";
const LISTING_CONCURRENCY: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionLocation {
  Durable(PathBuf),
  Legacy(PathBuf),
}

impl SessionLocation {
  #[must_use]
  pub fn from_path(path: PathBuf) -> Self {
    let legacy = path
      .extension()
      .is_some_and(|extension| extension.eq_ignore_ascii_case(LEGACY_EXTENSION));
    if legacy && !path.is_dir() {
      Self::Legacy(path)
    } else {
      Self::Durable(path)
    }
  }

  #[must_use]
  pub fn path(&self) -> &Path {
    {
      let (Self::Durable(path) | Self::Legacy(path)) = self;
      path
    }
  }

  #[must_use]
  pub fn storage_dir(&self) -> PathBuf {
    match self {
      Self::Durable(dir) => dir.clone(),
      Self::Legacy(file) => file.with_extension(""),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionListing {
  pub id: String,
  pub location: SessionLocation,
  pub cwd: String,
  pub modified: SystemTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedListing {
  Path(SessionLocation),
  Local(SessionListing),
  Global(SessionListing),
}

pub async fn list_sessions(sessions_dir: &Path, cx: &Context) -> Vec<SessionListing> {
  let Ok(mut entries) = tokio::fs::read_dir(sessions_dir).await else {
    return Vec::new();
  };
  let mut listed: Vec<(PathBuf, Option<String>, Form)> = Vec::new();
  while let Ok(Some(entry)) = entries.next_entry().await {
    let Ok(file_type) = entry.file_type().await else {
      continue;
    };
    let path = entry.path();
    let form = if file_type.is_dir() {
      Form::Dir {
        main: is_file(&path.join(MAIN_FILE)).await,
      }
    } else if file_type.is_file() {
      Form::File
    } else {
      Form::Other
    };
    listed.push((path, entry.file_name().into_string().ok(), form));
  }
  let seens: Vec<Seen<'_>> = listed
    .iter()
    .map(|(_, name, form)| Seen {
      name: name.as_deref(),
      form: *form,
    })
    .collect();
  let picks = rule::scan(&seens);
  let candidates: Vec<(PathBuf, Pick)> = listed
    .iter()
    .zip(&picks)
    .map(|((path, _, _), pick)| (path.clone(), pick.clone()))
    .collect();
  let facts: Vec<(Option<String>, Vec<SystemTime>)> = futures::stream::iter(candidates)
    .map(|(path, pick)| candidate_facts(path, pick, cx))
    .buffered(LISTING_CONCURRENCY)
    .collect()
    .await;
  let obs: Vec<Obs<'_>> = seens
    .iter()
    .zip(&facts)
    .map(|(seen, (cwd, times))| Obs {
      seen: *seen,
      cwd: cwd.as_deref(),
      times: times.clone(),
    })
    .collect();
  rule::rows(&obs)
    .into_iter()
    .filter_map(|row| {
      let (path, _, _) = listed.get(row.at)?;
      let cwd = facts.get(row.at)?.0.clone()?;
      let (id, location) = match row.pick {
        Pick::Store(id) => (id, SessionLocation::Durable(path.clone())),
        Pick::Legacy(id) => (id, SessionLocation::Legacy(path.clone())),
        Pick::Skip => return None,
      };
      Some(SessionListing {
        id,
        location,
        cwd,
        modified: row.time,
      })
    })
    .collect()
}

async fn candidate_facts(
  path: PathBuf,
  pick: Pick,
  cx: &Context,
) -> (Option<String>, Vec<SystemTime>) {
  match pick {
    Pick::Skip => (None, Vec::new()),
    Pick::Store(_) => (read_durable_cwd(&path, cx).await, file_times(&path).await),
    Pick::Legacy(_) => {
      let modified = tokio::fs::metadata(&path)
        .await
        .ok()
        .and_then(|metadata| metadata.modified().ok());
      (read_legacy_cwd(path).await, modified.into_iter().collect())
    }
  }
}

pub async fn most_recent_session_for_cwd(
  sessions_dir: &Path,
  cwd: &Path,
  cx: &Context,
) -> Option<SessionListing> {
  list_sessions(sessions_dir, cx)
    .await
    .into_iter()
    .find(|listing| session_cwd_matches(&listing.cwd, cwd))
}

/// # Errors
pub async fn resolve_session(
  selector: &str,
  cwd: &Path,
  sessions_dir: &Path,
  cx: &Context,
) -> Result<ResolvedListing, SessionSelectorError> {
  if looks_like_session_path(selector) {
    return Ok(ResolvedListing::Path(SessionLocation::from_path(
      PathBuf::from(selector),
    )));
  }
  let listings = list_sessions(sessions_dir, cx).await;
  let matched = match_saved_session(
    selector,
    &listings,
    |listing| listing.id.as_str(),
    |listing| session_cwd_matches(&listing.cwd, cwd),
  )?;
  Ok(match matched {
    SavedSessionMatch::Local(listing) => ResolvedListing::Local(listing.clone()),
    SavedSessionMatch::Global(listing) => ResolvedListing::Global(listing.clone()),
  })
}

pub async fn read_session_cwd(location: &SessionLocation, cx: &Context) -> Option<String> {
  match location {
    SessionLocation::Durable(dir) => read_durable_cwd(dir, cx).await,
    SessionLocation::Legacy(file) => {
      let storage_dir = location.storage_dir();
      if tokio::fs::try_exists(&storage_dir).await.unwrap_or(false) {
        read_durable_cwd(&storage_dir, cx).await
      } else {
        read_legacy_cwd(file.clone()).await
      }
    }
  }
}

async fn is_file(path: &Path) -> bool {
  tokio::fs::metadata(path)
    .await
    .is_ok_and(|metadata| metadata.is_file())
}

async fn read_legacy_cwd(file: PathBuf) -> Option<String> {
  tokio::task::spawn_blocking(move || read_session_header(&file))
    .await
    .ok()?
    .map(|header| header.cwd)
}

async fn file_times(dir: &Path) -> Vec<SystemTime> {
  let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
    return Vec::new();
  };
  let mut times = Vec::new();
  while let Ok(Some(entry)) = entries.next_entry().await {
    let Ok(metadata) = entry.metadata().await else {
      continue;
    };
    if !metadata.is_file() {
      continue;
    }
    times.extend(metadata.modified().ok());
  }
  times
}

#[derive(Debug, Clone, PartialEq)]
pub struct MainTranscript {
  pub main: ConversationId,
  pub agent: AgentState,
  pub entries: Vec<EntryRecord>,
}

#[derive(Debug, thiserror::Error)]
pub enum DiscoveryError {
  #[error("no durable session storage at {}", path.display())]
  NotDurable { path: PathBuf },
  #[error("session storage path {} is not UTF-8", path.display())]
  NotUtf8 { path: PathBuf },
  #[error(transparent)]
  Storage(#[from] StorageError),
  #[error(transparent)]
  Session(#[from] SessionError),
}

const ENTRY_PAGE_SIZE: usize = 256;

/// # Errors
pub async fn read_main_transcript(
  location: &SessionLocation,
  cx: &Context,
) -> Result<MainTranscript, DiscoveryError> {
  let dir = location.storage_dir();
  let (session, storage) = open_view(&dir, cx).await?;
  let read = async {
    let (main, agent) = main_agent(&session, cx).await?;
    let query = EntryQuery::new(main);
    let mut entries = Vec::new();
    let mut cursor = None;
    loop {
      let page = storage
        .scan_entries(&query, ENTRY_PAGE_SIZE, cursor.as_ref(), cx)
        .await?;
      entries.extend(page.items);
      if let Some(next) = page.next {
        cursor = Some(next);
      } else {
        break;
      }
    }
    entries.reverse();
    Ok::<_, DiscoveryError>(MainTranscript {
      main,
      agent: agent.unwrap_or_default(),
      entries,
    })
  }
  .await;
  close_view(&session, &dir, cx).await;
  read
}

/// # Errors
pub async fn read_session_document<D: DocToken>(
  location: &SessionLocation,
  token: &D,
  locator: D::Locator<'_>,
  cx: &Context,
) -> Result<Option<D::Value>, DiscoveryError> {
  let dir = location.storage_dir();
  let (session, _) = open_view(&dir, cx).await?;
  let read = snapshot_doc(&session, token, locator, cx)
    .await
    .map_err(DiscoveryError::Session);
  close_view(&session, &dir, cx).await;
  read
}

async fn read_durable_cwd(dir: &Path, cx: &Context) -> Option<String> {
  let (session, _) = match open_view(dir, cx).await {
    Ok(view) => view,
    Err(error) => {
      tracing::debug!(dir = %dir.display(), error = %error, "unreadable session storage");
      return None;
    }
  };
  let agent = main_agent(&session, cx).await;
  close_view(&session, dir, cx).await;
  match agent {
    Ok((_, agent)) => agent?.cwd,
    Err(error) => {
      tracing::debug!(dir = %dir.display(), error = %error, "unreadable session cwd");
      None
    }
  }
}

async fn open_view(
  dir: &Path,
  cx: &Context,
) -> Result<(Session, Arc<dyn Storage>), DiscoveryError> {
  if !is_file(&dir.join(MAIN_FILE)).await {
    return Err(DiscoveryError::NotDurable {
      path: dir.to_owned(),
    });
  }
  let Some(directory) = dir.to_str() else {
    return Err(::core::convert::Into::into(DiscoveryError::NotUtf8 {
      path: dir.to_owned(),
    }));
  };
  let storage: Arc<dyn Storage> = Arc::new(read_only::open_read_only(directory, cx).await?);
  Ok((Session::new(Arc::clone(&storage)), storage))
}

async fn close_view(session: &Session, dir: &Path, cx: &Context) {
  if let Err(error) = session.close(cx).await {
    tracing::debug!(dir = %dir.display(), error = %error, "closing a session storage view");
  }
}

async fn snapshot_doc<D: DocToken>(
  session: &Session,
  token: &D,
  locator: D::Locator<'_>,
  cx: &Context,
) -> SessionResult<Option<D::Value>> {
  if let Some(value) = session.snapshot(token, locator, cx).await? {
    from_json(&JsonValue::Object(value))
      .map(Some)
      .map_err(SessionError::other)
  } else {
    Ok(None)
  }
}

async fn main_agent(
  session: &Session,
  cx: &Context,
) -> SessionResult<(ConversationId, Option<AgentState>)> {
  let main = snapshot_doc(session, &SESSION_DOC, (), cx)
    .await?
    .and_then(|state| state.main)
    .unwrap_or(ROOT_CONVERSATION_ID);
  let agent = snapshot_doc(session, &AGENT_DOC, main, cx).await?;
  Ok((main, agent))
}
