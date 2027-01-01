#[cfg(test)]
pub(crate) mod tests;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eukhe_chord::context::Context;
use eukhe_durable::documents::{DocToken, SessionDoc};
use eukhe_durable::errors::StorageError;
use eukhe_durable::harness::agent::AGENT_DOC;
use eukhe_durable::harness::types::AgentState;
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::storage::jsonl::{self, JsonlGeneration, JsonlSnapshot};
use eukhe_durable::types::{ConversationId, EntryRecord, ROOT_CONVERSATION_ID};
use serde::{de::DeserializeOwned, Serialize};

use crate::storage::history::discovery::{
  looks_like_session_path, match_saved_session, session_cwd_matches, ListingBudget, ListingResult,
  SavedSessionMatch, SessionSelectorError,
};
use crate::storage::history::manager::read_session_header_checked;
use crate::storage::main_conversation::SESSION_DOC;
use crate::storage::staging::rule::{self, Form, Obs, Pick, Seen};

const LEGACY_EXTENSION: &str = "jsonl";

type SessionRead<T> = (AgentState, Option<T>, JsonlGeneration);

enum Projection {
  Documents,
  Transcript,
}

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
  pub fn into_path(self) -> PathBuf {
    let (Self::Durable(path) | Self::Legacy(path)) = self;
    path
  }

  #[must_use]
  pub fn session_id(&self) -> String {
    let name = match self {
      Self::Durable(dir) => dir.file_name(),
      Self::Legacy(file) => file.file_stem(),
    };
    name.map_or_default(|name| name.to_string_lossy().into_owned())
  }

  #[must_use]
  pub fn storage_dir(&self) -> PathBuf {
    match self {
      Self::Durable(dir) => dir.clone(),
      Self::Legacy(file) => file.with_extension(""),
    }
  }

  /// # Errors
  /// Returns a discovery error if the snapshot, transcript or document cannot be read.
  pub fn read_main_with_document<'a, T: Serialize + DeserializeOwned + 'static>(
    &self,
    token: &'a SessionDoc<T>,
    cx: &'a Context,
    visit: impl FnMut(EntryRecord) -> bool + Send + 'a,
  ) -> impl Future<Output = Result<SessionRead<T>, DiscoveryError>> + Send + 'a {
    let dir = self.storage_dir();
    async move {
      let view = open_view(&dir, cx, Projection::Transcript).await?;
      let (main, agent) = main_agent(&view, cx).await?;
      view.visit_entries(main, cx, visit).await?;
      let document = view.document(token, (), cx).await?;
      Ok((agent.unwrap_or_default(), document, view.into_generation()))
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

type Listed = (PathBuf, Option<String>, Form);

fn scan_directory(sessions_dir: &Path) -> ListingResult<(Vec<Listed>, ListingBudget)> {
  let mut budget = ListingBudget::new();
  let Ok(entries) = std::fs::read_dir(sessions_dir) else {
    return Ok((Vec::new(), budget));
  };
  let mut listed = Vec::new();
  for entry in entries {
    let Ok(entry) = entry else {
      continue;
    };
    let Ok(file_type) = entry.file_type() else {
      continue;
    };
    let path = entry.path();
    let form = if file_type.is_dir() {
      match jsonl::has_commit_log(&path) {
        Ok(false) => continue,
        Ok(true) => Form::Dir { main: true },
        Err(error) => {
          tracing::debug!(dir = %path.display(), %error, "unreadable session log");
          Form::Dir { main: false }
        }
      }
    } else if file_type.is_file() && path.extension().is_some_and(|ext| ext == LEGACY_EXTENSION) {
      Form::File
    } else {
      continue;
    };
    let name = entry.file_name().into_string().ok();
    budget.charge(512 + path.capacity() + name.as_ref().map_or(0, String::capacity))?;
    listed.push((path, name, form));
  }
  Ok((listed, budget))
}

fn seen(listed: &[Listed]) -> Vec<Seen<'_>> {
  listed
    .iter()
    .map(|(_, name, form)| Seen {
      name: name.as_deref(),
      form: *form,
    })
    .collect()
}

/// # Errors
pub fn session_candidates(
  sessions_dir: &Path,
) -> ListingResult<impl Iterator<Item = SessionLocation>> {
  let (listed, _) = scan_directory(sessions_dir)?;
  let picks = rule::scan(&seen(&listed));
  Ok(
    listed
      .into_iter()
      .zip(picks)
      .filter_map(|((path, _, _), pick)| match pick {
        Pick::Store(_) => Some(SessionLocation::Durable(path)),
        Pick::Legacy(_) => Some(SessionLocation::Legacy(path)),
        Pick::Skip => None,
      }),
  )
}

/// # Errors
pub async fn list_sessions(
  sessions_dir: &Path,
  cx: &Context,
) -> ListingResult<Vec<SessionListing>> {
  let dir = sessions_dir.to_owned();
  let (mut listed, mut budget) =
    match tokio::task::spawn_blocking(move || scan_directory(&dir)).await {
      Ok(listed) => listed?,
      Err(error) => {
        tracing::warn!(%error, "reading session directory failed");
        return Ok(Vec::new());
      }
    };
  let seens = seen(&listed);
  let picks = rule::scan(&seens);
  let mut facts = Vec::with_capacity(listed.len());
  for ((path, _, _), pick) in listed.iter().zip(picks) {
    let (cwd, times) = candidate_facts(path, pick, cx).await?;
    budget.charge(cwd.as_ref().map_or(0, String::capacity))?;
    facts.push((cwd, times));
  }
  let obs: Vec<Obs<'_>> = seens
    .iter()
    .zip(&mut facts)
    .map(|(seen, (cwd, times))| Obs {
      seen: *seen,
      cwd: cwd.as_deref(),
      times: std::mem::take(times),
    })
    .collect();
  let rows = rule::rows(&obs);
  drop(obs);
  drop(seens);
  Ok(
    rows
      .into_iter()
      .filter_map(|row| {
        let (path, _, _) = listed.get_mut(row.at)?;
        let cwd = facts.get_mut(row.at)?.0.take()?;
        let (id, location) = match row.pick {
          Pick::Store(id) => (id, SessionLocation::Durable(std::mem::take(path))),
          Pick::Legacy(id) => (id, SessionLocation::Legacy(std::mem::take(path))),
          Pick::Skip => return None,
        };
        Some(SessionListing {
          id,
          location,
          cwd,
          modified: row.time,
        })
      })
      .collect(),
  )
}

async fn candidate_facts(
  path: &Path,
  pick: Pick,
  cx: &Context,
) -> ListingResult<(Option<String>, Vec<SystemTime>)> {
  Ok(match pick {
    Pick::Skip => (None, Vec::new()),
    Pick::Store(_) => {
      let cwd = read_durable_cwd(path, cx).await;
      let path = path.to_owned();
      let times =
        tokio::task::spawn_blocking(move || jsonl::file_times(&path).max().into_iter().collect())
          .await
          .unwrap_or_default();
      (cwd, times)
    }
    Pick::Legacy(_) => {
      let modified = tokio::fs::metadata(path)
        .await
        .ok()
        .and_then(|metadata| metadata.modified().ok());
      (
        read_legacy_cwd(path.to_owned()).await?,
        modified.into_iter().collect(),
      )
    }
  })
}

/// # Errors
pub async fn most_recent_session_for_cwd(
  sessions_dir: &Path,
  cwd: &Path,
  cx: &Context,
) -> ListingResult<Option<SessionListing>> {
  Ok(
    list_sessions(sessions_dir, cx)
      .await?
      .into_iter()
      .find(|listing| session_cwd_matches(&listing.cwd, cwd)),
  )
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
  let listings = list_sessions(sessions_dir, cx).await?;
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
  match location.saved().ok()?? {
    SessionLocation::Durable(dir) => read_durable_cwd(&dir, cx).await,
    SessionLocation::Legacy(file) => read_legacy_cwd(file).await.ok().flatten(),
  }
}

async fn read_legacy_cwd(file: PathBuf) -> ListingResult<Option<String>> {
  tokio::task::spawn_blocking(move || {
    Ok(read_session_header_checked(&file)?.map(|header| header.cwd))
  })
  .await
  .unwrap_or(Ok(None))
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

impl MainTranscript {
  async fn read(view: &JsonlSnapshot, cx: &Context) -> Result<Self, DiscoveryError> {
    let (main, agent) = main_agent(view, cx).await?;
    let mut entries = Vec::new();
    view
      .visit_entries(main, cx, |entry| {
        entries.push(entry);
        true
      })
      .await?;
    Ok(Self {
      main,
      agent: agent.unwrap_or_default(),
      entries,
    })
  }
}

/// # Errors
pub async fn read_main_transcript(
  location: &SessionLocation,
  cx: &Context,
) -> Result<MainTranscript, DiscoveryError> {
  let view = open_view(&location.storage_dir(), cx, Projection::Transcript).await?;
  MainTranscript::read(&view, cx).await
}

/// # Errors
pub async fn read_session_document<D: DocToken>(
  location: &SessionLocation,
  token: &D,
  locator: D::Locator<'_>,
  cx: &Context,
) -> Result<Option<D::Value>, DiscoveryError> {
  let view = open_view(&location.storage_dir(), cx, Projection::Documents).await?;
  Ok(view.document(token, locator, cx).await?)
}

async fn read_durable_cwd(dir: &Path, cx: &Context) -> Option<String> {
  let view = match open_view(dir, cx, Projection::Documents).await {
    Ok(view) => view,
    Err(error) => {
      tracing::debug!(dir = %dir.display(), error = %error, "unreadable session storage");
      return None;
    }
  };
  match main_agent(&view, cx).await {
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
  projection: Projection,
) -> Result<JsonlSnapshot, DiscoveryError> {
  let Some(directory) = dir.to_str() else {
    if !jsonl::has_commit_log(dir).map_err(StorageError::failed)? {
      return Err(DiscoveryError::NotDurable {
        path: dir.to_owned(),
      });
    }
    return Err(::core::convert::Into::into(DiscoveryError::NotUtf8 {
      path: dir.to_owned(),
    }));
  };
  match projection {
    Projection::Documents => JsonlSnapshot::open_documents(directory, cx).await?,
    Projection::Transcript => JsonlSnapshot::open(directory, cx).await?,
  }
  .ok_or_else(|| DiscoveryError::NotDurable {
    path: dir.to_owned(),
  })
}

async fn main_agent(
  view: &JsonlSnapshot,
  cx: &Context,
) -> SessionResult<(ConversationId, Option<AgentState>)> {
  let main = view
    .document(&SESSION_DOC, (), cx)
    .await?
    .and_then(|state| state.main)
    .unwrap_or(ROOT_CONVERSATION_ID);
  let agent = view.document(&AGENT_DOC, main, cx).await?;
  Ok((main, agent))
}
