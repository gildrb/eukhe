use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use eukhe_durable::harness::Harness;
use eukhe_durable::session::{CommitListener, SessionResult, Unsubscribe};
use eukhe_durable::storage::jsonl::HistoryCommit;
use eukhe_durable::tree::{Applied, StateError, StateTree};
use eukhe_durable::types::CommitPublication;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeCursor {
  Building,
  Ready(usize),
  Failed,
}

enum Slot {
  Building,
  Ready(Box<StateTree>),
  Failed,
}

type Subscription = Arc<Mutex<Option<Unsubscribe>>>;

pub struct LiveStateTree {
  slot: Arc<Mutex<Slot>>,
  cursor: watch::Receiver<TreeCursor>,
  subscription: Subscription,
  recorder: JoinHandle<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn report(results: Vec<Result<Applied, StateError>>) {
  for result in results {
    match result {
      Ok(Applied::Accepted) => {}
      Ok(Applied::Rejected) => tracing::warn!("state tree rejected a record"),
      Err(error) => tracing::warn!(%error, "state tree change not recorded"),
    }
  }
}

fn unsubscribe(subscription: &Subscription) {
  if let Some(unsubscribe) = lock(subscription).take() {
    unsubscribe.unsubscribe();
  }
}

struct FailOnPanic {
  slot: Arc<Mutex<Slot>>,
  cursor: Arc<watch::Sender<TreeCursor>>,
  subscription: Subscription,
}

impl FailOnPanic {
  fn fail(&self) {
    *lock(&self.slot) = Slot::Failed;
    self.cursor.send_replace(TreeCursor::Failed);
    unsubscribe(&self.subscription);
  }
}

impl Drop for FailOnPanic {
  fn drop(&mut self) {
    if std::thread::panicking() {
      tracing::error!("state tree recorder panicked");
      self.fail();
    }
  }
}

impl LiveStateTree {
  /// # Errors
  pub(crate) fn start(
    harness: &Harness,
    take_history: impl FnOnce() -> Vec<HistoryCommit>,
  ) -> SessionResult<Self> {
    let (queue, commits) = mpsc::unbounded_channel::<CommitPublication>();
    let listener: CommitListener = Arc::new(move |publication, _| {
      let _ = queue.send(publication.clone());
    });
    let subscription: Subscription =
      Arc::new(Mutex::new(Some(harness.subscribe_commits(listener)?)));
    let history = take_history();
    let slot = Arc::new(Mutex::new(Slot::Building));
    let (cursor_sender, cursor) = watch::channel(TreeCursor::Building);
    let recorder = tokio::spawn(record_commits(
      history,
      commits,
      FailOnPanic {
        slot: Arc::clone(&slot),
        cursor: Arc::new(cursor_sender),
        subscription: Arc::clone(&subscription),
      },
    ));
    Ok(Self {
      slot,
      cursor,
      subscription,
      recorder,
    })
  }

  pub async fn read<R>(&self, read: impl FnOnce(&StateTree) -> R) -> Option<R> {
    let mut cursor = self.cursor.clone();
    let _ = cursor
      .wait_for(|cursor| *cursor != TreeCursor::Building)
      .await;
    match &*lock(&self.slot) {
      Slot::Ready(tree) => Some(read(tree)),
      Slot::Building | Slot::Failed => None,
    }
  }

  #[must_use]
  pub fn cursor(&self) -> watch::Receiver<TreeCursor> {
    self.cursor.clone()
  }
}

impl Drop for LiveStateTree {
  fn drop(&mut self) {
    unsubscribe(&self.subscription);
    self.recorder.abort();
  }
}

#[tracing::instrument(skip_all)]
async fn record_commits(
  history: Vec<HistoryCommit>,
  mut commits: mpsc::UnboundedReceiver<CommitPublication>,
  guard: FailOnPanic,
) {
  let started = Instant::now();
  let commit_count = history.len();
  let built = tokio::task::spawn_blocking(move || StateTree::from_history(&history)).await;
  let (tree, results) = match built {
    Ok(built) => built,
    Err(error) => {
      tracing::error!(%error, "state tree build failed");
      guard.fail();
      return;
    }
  };
  report(results);
  tracing::debug!(
    commits = commit_count,
    records = tree.cursor(),
    nodes = tree.tree().len(),
    elapsed_us = started.elapsed().as_micros(),
    "state tree built"
  );
  {
    let mut slot = lock(&guard.slot);
    guard.cursor.send_replace(TreeCursor::Ready(tree.cursor()));
    *slot = Slot::Ready(Box::new(tree));
  }
  let mut batch = Vec::new();
  while commits.recv_many(&mut batch, 256).await > 0 {
    let mut slot = lock(&guard.slot);
    match &mut *slot {
      Slot::Ready(tree) => {
        for publication in batch.drain(..) {
          report(tree.record(&publication));
        }
        let next = TreeCursor::Ready(tree.cursor());
        guard.cursor.send_if_modified(|cursor| {
          let changed = *cursor != next;
          *cursor = next;
          changed
        });
      }
      Slot::Building | Slot::Failed => return,
    }
  }
}
