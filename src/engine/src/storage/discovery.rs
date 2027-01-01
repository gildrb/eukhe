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
use futures::future::join_all;
use serde::{de::DeserializeOwned, Serialize};

use crate::storage::history::discovery::{
  looks_like_session_path, match_saved_session, session_cwd_matches, ListingBudget, ListingResult,
  SavedSessionMatch, SessionSelectorError,
};
use crate::storage::history::manager::read_session_header_checked;
use crate::storage::main_conversation::SESSION_DOC;
use crate::storage::staging::rule::{self, Form, Obs, Pick, Seen};

const LEGACY_EXTENSION: &str = "jsonl";
const CONCURRENT_READS: usize = 4;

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
  discover(sessions_dir, None, cx).await
}

enum CandidateCwd {
  Deferred,
  Read(Option<String>),
}

struct Candidate {
  path: PathBuf,
  name: Option<String>,
  form: Form,
  pick: Pick,
  modified: Option<SystemTime>,
  cwd_bound: Option<u64>,
}

impl Candidate {
  async fn read_cwd(&self, defer: bool, cx: &Context) -> ListingResult<CandidateCwd> {
    Ok(match self.pick {
      Pick::Skip => CandidateCwd::Read(None),
      Pick::Store(_) if defer => CandidateCwd::Deferred,
      Pick::Store(_) => CandidateCwd::Read(read_durable_cwd(&self.path, cx).await),
      Pick::Legacy(_) => CandidateCwd::Read(read_legacy_cwd(self.path.clone()).await?),
    })
  }
}

fn durable_metadata(path: &Path) -> (Option<SystemTime>, Option<u64>) {
  let Ok(files) = std::fs::read_dir(path) else {
    return (None, None);
  };
  let mut modified = None;
  let mut document_bytes = Some(0_u64);
  for file in files {
    let Ok((name, metadata)) = file.and_then(|file| Ok((file.file_name(), file.metadata()?)))
    else {
      document_bytes = None;
      continue;
    };
    if metadata.is_file() {
      modified = modified.max(metadata.modified().ok());
      if name.as_encoded_bytes().starts_with(b"doc-") {
        document_bytes = document_bytes.and_then(|bytes| bytes.checked_add(metadata.len()));
      }
    }
  }
  (modified, document_bytes)
}

fn scan_candidates(dir: &Path) -> ListingResult<(Vec<Candidate>, ListingBudget)> {
  let (listed, budget) = scan_directory(dir)?;
  let picks = rule::scan(&seen(&listed));
  let candidates = listed
    .into_iter()
    .zip(picks)
    .map(|((path, name, form), pick)| {
      let (modified, cwd_bound) = match pick {
        Pick::Skip => (None, Some(0)),
        Pick::Store(_) => durable_metadata(&path),
        Pick::Legacy(_) => std::fs::metadata(&path).map_or((None, None), |metadata| {
          (metadata.modified().ok(), Some(metadata.len()))
        }),
      };
      Candidate {
        path,
        name,
        form,
        pick,
        modified,
        cwd_bound,
      }
    })
    .collect();
  Ok((candidates, budget))
}

async fn discover(
  sessions_dir: &Path,
  newest_for: Option<&Path>,
  cx: &Context,
) -> ListingResult<Vec<SessionListing>> {
  let dir = sessions_dir.to_owned();
  let (mut candidates, mut budget) =
    match tokio::task::spawn_blocking(move || scan_candidates(&dir)).await {
      Ok(listed) => listed?,
      Err(error) => {
        tracing::warn!(%error, "reading session directory failed");
        return Ok(Vec::new());
      }
    };
  let defer = newest_for.is_some()
    && candidates
      .iter()
      .try_fold(0_u64, |sum, candidate| {
        sum.checked_add(candidate.cwd_bound?)
      })
      .is_some_and(|bound| budget.covers(bound));
  let mut cwds = Vec::with_capacity(candidates.len());
  for batch in candidates.chunks(CONCURRENT_READS) {
    let reads = batch.iter().map(|candidate| candidate.read_cwd(defer, cx));
    for read in join_all(reads).await {
      let cwd = read?;
      if let CandidateCwd::Read(Some(value)) = &cwd {
        budget.charge(value.capacity())?;
      }
      cwds.push(cwd);
    }
  }
  let target = newest_for.map(|cwd| std::path::absolute(cwd).unwrap_or_else(|_| cwd.to_owned()));
  let target = target.as_deref().map(Path::to_string_lossy);
  let obs: Vec<_> = candidates
    .iter()
    .zip(&cwds)
    .map(|(candidate, cwd)| Obs {
      seen: Seen {
        name: candidate.name.as_deref(),
        form: candidate.form,
      },
      cwd: match cwd {
        CandidateCwd::Deferred => target.as_deref(),
        CandidateCwd::Read(value) => value.as_deref(),
      },
      times: candidate.modified.into_iter().collect(),
    })
    .collect();
  let rows = rule::rows(&obs);
  drop(obs);
  let mut listings = Vec::with_capacity(if newest_for.is_some() { 1 } else { rows.len() });
  for row in rows {
    let Some(candidate) = candidates.get_mut(row.at) else {
      continue;
    };
    let cwd = match cwds.get_mut(row.at) {
      Some(CandidateCwd::Deferred) => {
        let Some(cwd) = read_durable_cwd(&candidate.path, cx).await else {
          continue;
        };
        budget.charge(cwd.capacity())?;
        cwd
      }
      Some(CandidateCwd::Read(Some(value))) => std::mem::take(value),
      Some(CandidateCwd::Read(None)) | None => continue,
    };
    if newest_for.is_some_and(|target| !session_cwd_matches(&cwd, target)) {
      continue;
    }
    let path = std::mem::take(&mut candidate.path);
    let (id, location) = match row.pick {
      Pick::Store(id) => (id, SessionLocation::Durable(path)),
      Pick::Legacy(id) => (id, SessionLocation::Legacy(path)),
      Pick::Skip => continue,
    };
    listings.push(SessionListing {
      id,
      location,
      cwd,
      modified: row.time,
    });
    if newest_for.is_some() {
      break;
    }
  }
  Ok(listings)
}

/// # Errors
pub async fn most_recent_session_for_cwd(
  sessions_dir: &Path,
  cwd: &Path,
  cx: &Context,
) -> ListingResult<Option<SessionListing>> {
  Ok(discover(sessions_dir, Some(cwd), cx).await?.pop())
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

#[tokio::test]
async fn newest_match_does_not_hide_aggregate_catalog_limit() -> anyhow::Result<()> {
  let fixture = tests::fixture();
  let header_cwd = "a".repeat(16 * 1024 * 1024 - 8192);
  for name in ["one", "two"] {
    fixture.legacy(name, Path::new(&header_cwd));
  }
  let older = fixture.legacy("old", Path::new(&"b".repeat(32 * 1024)));
  crate::storage::import_legacy_session(&older, &fixture.sessions.join("old"), tests::cx()).await?;
  let target = fixture.project("target");
  let newest = fixture.legacy("new", &target);
  std::fs::File::options()
    .write(true)
    .open(newest)?
    .set_modified(SystemTime::now() + std::time::Duration::from_secs(60))?;
  assert_eq!(
    most_recent_session_for_cwd(&fixture.sessions, &target, tests::cx()).await,
    Err(SessionSelectorError::CatalogLimit)
  );
  Ok(())
}
