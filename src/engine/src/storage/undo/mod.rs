mod hooks;
mod prune;
mod restore;
mod store;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_bend::rules::undo::{self as rules, Act, Event, Reach, Row, Seen, Snapshots};
use eukhe_chord::context::Context;
use eukhe_chord::json::{from_json, JsonValue};
use eukhe_durable::harness::effects::{read_effects_state, run_report, EffectsState};
use eukhe_durable::harness::{LiveState, LIVE_DOC};
use eukhe_durable::types::{SubmissionId, TaskId};
use eukhe_types::effects::RanEffect;
use eukhe_types::undo::{DiffScope, TurnDiffReply, UndoReply};
use futures::future::{BoxFuture, Shared};
use futures::FutureExt;

use crate::session::EukheSession;

pub(crate) use hooks::extension;
pub use prune::prune_snapshots;

use store::{Blob, Change, Listing, Loaded, Store};

const SNAPSHOTS_DIR: &str = "snapshots";

const DIFF_CAP_BYTES: usize = 1024 * 1024;

const REASON_CHARS: usize = 200;

/// # Errors
pub async fn undo_turn(session: &EukheSession, cx: &Context) -> Result<UndoReply, UndoError> {
  let Some(snapshots) = session.turn_snapshots() else {
    return Err(::core::convert::Into::into(UndoError::NoSnapshots));
  };
  let main = session.main().id();
  let live = session
    .harness()
    .snapshot(&LIVE_DOC, main, cx)
    .await?
    .map(|value| from_json::<LiveState>(&JsonValue::Object(value)))
    .transpose()
    .map_err(eukhe_durable::session::SessionError::from)?
    .and_then(|state| state.run);
  if live.is_some() {
    return Err(UndoError::RunInProgress);
  }
  let ledger = read_effects_state(session.harness(), main, cx).await?;
  snapshots.undo(&ledger).await
}

/// # Errors
pub async fn turn_diff(
  session: &EukheSession,
  scope: DiffScope,
) -> Result<TurnDiffReply, UndoError> {
  let Some(snapshots) = session.turn_snapshots() else {
    return Err(::core::convert::Into::into(UndoError::NoSnapshots));
  };
  snapshots.ready().await;
  snapshots.diff(scope).await
}

fn kept(loaded: &Loaded, turn: u64) -> Result<(), UndoError> {
  loaded.lost.get(&turn).map_or(Ok(()), |reason| {
    Err(UndoError::NoTurnSnapshot {
      turn,
      reason: reason.clone(),
    })
  })
}

fn not_undone(ledger: &EffectsState, run: Option<u64>) -> Result<Vec<RanEffect>, UndoError> {
  let Some(run) = run else {
    return Ok(Vec::new());
  };
  Ok(run_report(ledger, run)?.ran)
}

fn existing<T>(result: std::io::Result<T>) -> std::io::Result<Option<T>> {
  eukhe_platform::fs::missing(result)
}

#[derive(Debug, thiserror::Error)]
pub enum UndoError {
  #[error("Nothing to undo")]
  NothingToUndo,
  #[error("No prompt to compare with yet")]
  NothingToDiff,
  #[error("A run is going: /undo is refused until it ends")]
  RunInProgress,
  #[error("Cannot reserve the workspace for /undo: {0}")]
  Workspace(String),
  #[error("This session keeps no workspace snapshots")]
  NoSnapshots,
  #[error("Prompt {turn} has no workspace snapshot (taking it failed: {reason}), so /undo and /diff cannot go back past its start; nothing changed")]
  NoTurnSnapshot { turn: u64, reason: String },
  #[error("This session's workspace snapshots cannot be used since a prompt started without reading them ({reason}); nothing changed")]
  Unread { reason: String },
  #[error("The workspace has {files} files, more than a snapshot takes")]
  TooLarge { files: usize },
  #[error("The compiled core answered {0} to {1}")]
  Answer(String, &'static str),
  #[error("{detail}")]
  Git { detail: String, status: Option<i32> },
  #[error(transparent)]
  Session(#[from] eukhe_durable::session::SessionError),
  #[error(transparent)]
  Io(#[from] std::io::Error),
  #[error(transparent)]
  Core(#[from] eukhe_bend::Error),
}

impl UndoError {
  fn git(detail: &str) -> Self {
    Self::Git {
      detail: detail.to_owned(),
      status: None,
    }
  }
}

#[must_use]
pub fn snapshots_dir(agent_dir: &Path) -> Option<PathBuf> {
  Some(eukhe_platform::dirs::work_root_of(agent_dir)?.join(SNAPSHOTS_DIR))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TurnKey {
  Run(SubmissionId),
  Task(TaskId),
}

enum Pending {
  Idle,
  Taking {
    turn: TurnKey,
    done: Shared<BoxFuture<'static, ()>>,
  },
}

pub struct TurnSnapshots {
  store: Store,
  agent_dir: PathBuf,
  gate: tokio::sync::Mutex<()>,
  pending: Mutex<Pending>,
}

impl std::fmt::Debug for TurnSnapshots {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter
      .debug_struct("TurnSnapshots")
      .field("store", &self.store)
      .finish_non_exhaustive()
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
  path: String,
  before: Option<Blob>,
  now: Option<Blob>,
  reach: Reach,
}

struct Comparison {
  before: String,
  now: String,
  entries: Vec<Entry>,
}

impl TurnSnapshots {
  #[must_use]
  pub fn open(agent_dir: &Path, session_id: &str, workspace: &Path) -> Option<Self> {
    let work_root = eukhe_platform::dirs::work_root_of(agent_dir)?;
    let git_dir = work_root
      .join(SNAPSHOTS_DIR)
      .join(format!("{session_id}.git"));
    let state = [agent_dir.to_path_buf(), work_root];
    Some(Self {
      store: Store::new(git_dir, workspace.to_path_buf(), &state),
      agent_dir: agent_dir.to_owned(),
      gate: tokio::sync::Mutex::new(()),
      pending: Mutex::new(Pending::Idle),
    })
  }

  pub(crate) fn begin(self: &Arc<Self>, turn: TurnKey, run: u64) {
    let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
    match &*pending {
      Pending::Taking { turn: taking, .. } if *taking == turn => return,
      Pending::Taking { .. } | Pending::Idle => {}
    }
    let this = Arc::clone(self);
    let done = async move {
      if let Err(error) = this.take_turn(run).await {
        tracing::warn!(%error, "the turn's workspace snapshot failed");
      }
    }
    .boxed()
    .shared();
    tokio::spawn(done.clone());
    *pending = Pending::Taking { turn, done };
  }

  pub(crate) async fn ready(&self) {
    let done = {
      let pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
      let Pending::Taking { done, .. } = &*pending else {
        return;
      };
      done.clone()
    };
    done.await;
  }

  /// # Errors
  pub async fn take_turn(&self, run: u64) -> Result<u64, UndoError> {
    let _gate = self.gate.lock().await;
    let (old, prefetched) = match tokio::try_join!(
      biased;
      self.store.load(),
      async { Ok(self.store.prefetch().await) },
    ) {
      Ok(loaded) => loaded,
      Err(error @ UndoError::Unread { .. }) => return Err(error),
      Err(error) => {
        self.lose(None, &error);
        return Err(error);
      }
    };
    let turn = old
      .state
      .live
      .iter()
      .chain(old.state.base.iter())
      .max()
      .map_or(1, |turn| turn.saturating_add(1));
    self
      .start_turn(turn, run, &old.state, prefetched)
      .await
      .inspect_err(|error| self.lose(Some(turn), error))?;
    Ok(turn)
  }

  async fn start_turn(
    &self,
    turn: u64,
    run: u64,
    old: &Snapshots,
    prefetched: Option<Listing>,
  ) -> Result<(), UndoError> {
    let (new, act) = rules::step(old, Event::TurnStart { turn })?;
    match act {
      Act::Took => {}
      Act::Restore { .. } | Act::Refused | Act::Compare { .. } | Act::NoSnapshot => {
        return Err(UndoError::Answer(format!("{act:?}"), "a turn start"));
      }
    }
    let tree = self.store.keep(turn, prefetched).await?;
    self.store.keep_run(turn, run)?;
    if new.base == Some(turn) && old.base != Some(turn) {
      self.store.keep_base(turn, &tree).await?;
    }
    self.store.forget(old, &new).await
  }

  fn lose(&self, turn: Option<u64>, error: &UndoError) {
    let reason = error.to_string();
    let reason = reason.lines().next().unwrap_or_default().trim();
    let reason: String = reason.chars().take(REASON_CHARS).collect();
    if let Err(record) = self.store.lose(turn, &reason) {
      tracing::warn!(%record, %error, "recording a turn without a workspace snapshot failed");
    }
  }

  /// # Errors
  pub async fn undo(&self, ledger: &EffectsState) -> Result<UndoReply, UndoError> {
    let _gate = self.gate.lock().await;
    let old = self.store.load().await?;
    let (new, act) = rules::step(&old.state, Event::Undo)?;
    let turn = match act {
      Act::Restore { turn } => turn,
      Act::Refused => return Err(UndoError::NothingToUndo),
      Act::Took | Act::Compare { .. } | Act::NoSnapshot => {
        return Err(UndoError::Answer(format!("{act:?}"), "/undo"));
      }
    };
    kept(&old, turn)?;
    let not_undone = not_undone(ledger, self.store.run_of(turn)?)?;
    let agent_dir = self.agent_dir.clone();
    let workspace = self.store.workspace().to_owned();
    let _lease = tokio::task::spawn_blocking(move || {
      let claims = crate::execution::claims::Claims::new(&agent_dir, "/undo");
      claims.claim(&[workspace])?;
      Ok::<_, anyhow::Error>(claims)
    })
    .await
    .map_err(|error| UndoError::Workspace(error.to_string()))?
    .map_err(|error| UndoError::Workspace(error.to_string()))?;
    let entries = self.compare(turn).await?.entries;
    let fixes = rules::fixes(&rows_of(&entries))?;
    let restored = restore::apply(&self.store, entries, &fixes).await?;
    self.store.forget(&old.state, &new).await?;
    let left = new
      .live
      .iter()
      .take_while(|turn| !old.lost.contains_key(turn))
      .count();
    Ok(UndoReply {
      restored,
      turn,
      left: u64::try_from(left).unwrap_or(u64::MAX),
      not_undone,
    })
  }

  /// # Errors
  pub async fn diff(&self, scope: DiffScope) -> Result<TurnDiffReply, UndoError> {
    let _gate = self.gate.lock().await;
    let old = self.store.load().await?;
    let (_, act) = rules::step(&old.state, Event::Diff(scope))?;
    let turn = match act {
      Act::Compare { turn } => turn,
      Act::NoSnapshot => return Err(UndoError::NothingToDiff),
      Act::Took | Act::Restore { .. } | Act::Refused => {
        return Err(UndoError::Answer(format!("{act:?}"), "/diff"));
      }
    };
    kept(&old, turn)?;
    let Comparison {
      before,
      now,
      entries,
    } = self.compare(turn).await?;
    let seens = rules::seens(&rows_of(&entries))?;
    let mut paths = Vec::new();
    let mut skipped = Vec::new();
    for (entry, seen) in entries.into_iter().zip(seens) {
      match seen {
        Seen::Differs => paths.push(entry.path),
        Seen::Skipped => skipped.push(entry.path),
        Seen::Same => {}
      }
    }
    let diff = self.store.unified(&before, &now, &paths).await?;
    Ok(TurnDiffReply {
      diff: cut(diff),
      paths,
      skipped,
    })
  }

  async fn compare(&self, turn: u64) -> Result<Comparison, UndoError> {
    let (mut snapshot, prefetched) = tokio::try_join!(
      biased;
      self.store.snapshot(turn),
      async { Ok(self.store.prefetch().await) },
    )?;
    let mut now = self.store.take(prefetched).await?;
    let changes = self.store.changes(&snapshot.tree, &now.tree).await?;
    let gone: Vec<_> = changes
      .iter()
      .filter(|change| change.now.is_none())
      .map(|change| &change.path)
      .collect();
    let ignored = self.store.ignored(gone).await?;
    snapshot.held.append(&mut now.held);
    Ok(Comparison {
      before: snapshot.tree,
      now: now.tree,
      entries: entries_of(changes, snapshot.held, &ignored),
    })
  }
}

fn is_held(path: &str, held: &BTreeSet<String>) -> bool {
  held.contains(path)
    || held
      .iter()
      .any(|dir| dir.ends_with('/') && path.starts_with(dir.as_str()))
}

fn entries_of(
  changes: Vec<Change>,
  mut held: BTreeSet<String>,
  ignored: &BTreeSet<String>,
) -> Vec<Entry> {
  let mut entries: Vec<Entry> = changes
    .into_iter()
    .map(|change| Entry {
      reach: if is_held(&change.path, &held) || ignored.contains(&change.path) {
        Reach::Held
      } else {
        Reach::Open
      },
      path: change.path,
      before: change.before,
      now: change.now,
    })
    .collect();
  let named: BTreeSet<_> = entries.iter().map(|entry| &entry.path).collect();
  held.retain(|path| !named.contains(path));
  entries.extend(held.into_iter().map(|path| Entry {
    path,
    before: None,
    now: None,
    reach: Reach::Held,
  }));
  entries.sort_by(|a, b| a.path.cmp(&b.path));
  entries
}

fn rows_of<'a>(entries: &'a [Entry]) -> Vec<Row> {
  let mut numbers = BTreeMap::new();
  let mut number = |blob: &'a Blob| {
    let next = u64::try_from(numbers.len()).unwrap_or(u64::MAX);
    *numbers.entry(blob).or_insert(next)
  };
  entries
    .iter()
    .map(|entry| Row {
      before: entry.before.as_ref().map(&mut number),
      now: entry.now.as_ref().map(&mut number),
      reach: entry.reach,
    })
    .collect()
}

fn cut(diff: String) -> String {
  if diff.len() <= DIFF_CAP_BYTES {
    return diff;
  }
  let end = diff.floor_char_boundary(DIFF_CAP_BYTES);
  format!(
    "{}\n[the diff is cut at {} MiB]\n",
    &diff[..end],
    DIFF_CAP_BYTES / (1024 * 1024)
  )
}
