use std::sync::{Arc, Mutex};

use indexmap::IndexMap;

use crate::callback::{Disposer, Outcome};
use crate::context::{with_cancel, CancelContext, Context, BACKGROUND_CONTEXT};
use crate::error::{ChordError, ErrorReporter};
use crate::sync::lock;
use crate::task::spawn_detached;

use super::handle::SlotTarget;

pub(crate) trait InstanceDirectoryEntry: Send + Sync {
  fn key(&self) -> &str;
  fn generation(&self) -> u64;
  fn service(&self) -> SlotTarget;
  fn deactivate(&self);
}

pub(crate) type InstanceObserver = Arc<dyn Fn(SlotTarget, Context) -> Outcome + Send + Sync>;

/// One observer's task list.
type ObserverTasks<E> = Vec<(Arc<E>, CancelContext)>;

/// An observer's phase: holding its observed tasks, or closed.
enum ObserverPhase<E> {
  Observing(ObserverTasks<E>),
  /// The observer yielded its tasks on close.
  Closed,
}

impl<E> ObserverPhase<E> {
  /// Start observing `entry`: a context when it is not already observed.
  fn observe(self, entry: &Arc<E>) -> (Self, Option<Context>) {
    match self {
      Self::Closed => (Self::Closed, None),
      Self::Observing(mut tasks) => {
        if tasks.iter().any(|(task, _)| Arc::ptr_eq(task, entry)) {
          return (Self::Observing(tasks), None);
        }
        let (context, cancel) = with_cancel(&BACKGROUND_CONTEXT);
        tasks.push((Arc::clone(entry), cancel));
        (Self::Observing(tasks), Some(context))
      }
    }
  }

  /// Remove `entry`'s task and hand back its cancel context.
  fn remove(self, entry: &Arc<E>) -> (Self, Option<CancelContext>) {
    match self {
      Self::Closed => (Self::Closed, None),
      Self::Observing(mut tasks) => {
        let Some(position) = tasks.iter().position(|(task, _)| Arc::ptr_eq(task, entry)) else {
          return (Self::Observing(tasks), None);
        };
        let (_, cancel) = tasks.remove(position);
        (Self::Observing(tasks), Some(cancel))
      }
    }
  }

  /// Close the observer and hand back its tasks, to cancel once the lock is
  /// released. A closed observer yields none.
  fn close(self) -> (Self, Option<ObserverTasks<E>>) {
    match self {
      Self::Observing(tasks) => (Self::Closed, Some(tasks)),
      Self::Closed => (Self::Closed, None),
    }
  }
}

struct Observer<E> {
  handler: InstanceObserver,
  phase: ObserverPhase<E>,
}

fn close_observer<E>(observer: &Arc<Mutex<Observer<E>>>) -> Option<Vec<(Arc<E>, CancelContext)>> {
  let mut guard = lock(observer);
  let phase = std::mem::replace(&mut guard.phase, ObserverPhase::Closed);
  let (next, tasks) = phase.close();
  guard.phase = next;
  tasks
}

/// The directory's lifecycle.
enum DirectoryPhase<E> {
  /// Observers start on insertion only after [`ready`](InstanceDirectory::ready).
  Pending {
    entries: IndexMap<String, Arc<E>>,
    observers: Vec<Arc<Mutex<Observer<E>>>>,
  },
  /// Observers start on insertion right away.
  Ready {
    entries: IndexMap<String, Arc<E>>,
    observers: Vec<Arc<Mutex<Observer<E>>>>,
  },
  /// Disposed: no further entries or observers.
  Disposed,
}

impl<E: InstanceDirectoryEntry + 'static> DirectoryPhase<E> {
  /// Become ready, answering the starts to run once the lock is released.
  fn ready(self) -> Result<(Self, Vec<Start>), Self> {
    match self {
      Self::Pending { entries, observers } => {
        let starts = entries
          .values()
          .flat_map(|entry| start_all_in(&observers, entry))
          .collect();
        Ok((Self::Ready { entries, observers }, starts))
      }
      ready @ Self::Ready { .. } => Ok((ready, Vec::new())),
      disposed @ Self::Disposed => Err(disposed),
    }
  }

  fn observer_count(&self) -> usize {
    match self {
      Self::Pending { observers, .. } | Self::Ready { observers, .. } => observers.len(),
      Self::Disposed => 0,
    }
  }

  fn values(&self) -> Vec<Arc<E>> {
    match self {
      Self::Pending { entries, .. } | Self::Ready { entries, .. } => {
        entries.values().cloned().collect()
      }
      Self::Disposed => Vec::new(),
    }
  }

  fn get(&self, key: &str) -> Option<Arc<E>> {
    match self {
      Self::Pending { entries, .. } | Self::Ready { entries, .. } => entries.get(key).cloned(),
      Self::Disposed => None,
    }
  }
}

pub(crate) struct InstanceDirectory<E: InstanceDirectoryEntry + 'static> {
  state: Arc<Mutex<DirectoryPhase<E>>>,
  report: ErrorReporter,
}

impl<E: InstanceDirectoryEntry + 'static> Clone for InstanceDirectory<E> {
  fn clone(&self) -> Self {
    Self {
      state: Arc::clone(&self.state),
      report: Arc::clone(&self.report),
    }
  }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Readiness {
  Ready,
  Pending,
}

#[derive(Clone, Copy)]
pub(crate) enum ExistingInstance {
  Reject,
  Replace,
}

struct Start {
  handler: InstanceObserver,
  service: SlotTarget,
  context: Context,
}

impl<E: InstanceDirectoryEntry + 'static> InstanceDirectory<E> {
  pub(crate) fn new(readiness: Readiness, report: ErrorReporter) -> Self {
    let phase = match readiness {
      Readiness::Ready => DirectoryPhase::Ready {
        entries: IndexMap::new(),
        observers: Vec::new(),
      },
      Readiness::Pending => DirectoryPhase::Pending {
        entries: IndexMap::new(),
        observers: Vec::new(),
      },
    };
    Self {
      state: Arc::new(Mutex::new(phase)),
      report,
    }
  }

  fn transition<T>(&self, apply: impl FnOnce(DirectoryPhase<E>) -> (DirectoryPhase<E>, T)) -> T {
    let mut state = lock(&self.state);
    let phase = std::mem::replace(&mut *state, DirectoryPhase::Disposed);
    let (next, output) = apply(phase);
    *state = next;
    output
  }

  pub(crate) fn observer_count(&self) -> usize {
    lock(&self.state).observer_count()
  }

  pub(crate) fn values(&self) -> Vec<Arc<E>> {
    lock(&self.state).values()
  }

  pub(crate) fn get(&self, key: &str) -> Option<Arc<E>> {
    lock(&self.state).get(key)
  }

  pub(crate) fn insert(
    &self,
    entry: &Arc<E>,
    existing: ExistingInstance,
  ) -> Result<(), ChordError> {
    let result = self.transition(|phase| match phase {
      DirectoryPhase::Disposed => (
        DirectoryPhase::Disposed,
        Err(ChordError::error("Keyed service directory is disposed")),
      ),
      DirectoryPhase::Pending {
        mut entries,
        observers,
      } => {
        let result = insert_entry(&mut entries, &observers, entry, existing, false);
        (DirectoryPhase::Pending { entries, observers }, result)
      }
      DirectoryPhase::Ready {
        mut entries,
        observers,
      } => {
        let result = insert_entry(&mut entries, &observers, entry, existing, true);
        (DirectoryPhase::Ready { entries, observers }, result)
      }
    });
    let (removed, starts) = result?;
    if let Some(removed) = removed {
      removed.finish();
    }
    self.run(starts);
    Ok(())
  }

  pub(crate) fn remove(&self, entry: &Arc<E>) {
    let removed = self.transition(|phase| match phase {
      DirectoryPhase::Pending {
        mut entries,
        observers,
      } => {
        let removed = remove_locked(&mut entries, &observers, entry);
        (DirectoryPhase::Pending { entries, observers }, removed)
      }
      DirectoryPhase::Ready {
        mut entries,
        observers,
      } => {
        let removed = remove_locked(&mut entries, &observers, entry);
        (DirectoryPhase::Ready { entries, observers }, removed)
      }
      DirectoryPhase::Disposed => (DirectoryPhase::Disposed, None),
    });
    if let Some(removed) = removed {
      removed.finish();
    }
  }

  pub(crate) fn ready(&self) -> Result<(), ChordError> {
    let starts = self.transition(|phase| match phase.ready() {
      Ok((next, starts)) => (next, Ok(starts)),
      Err(next) => (
        next,
        Err(ChordError::error("Keyed service directory is disposed")),
      ),
    })?;
    self.run(starts);
    Ok(())
  }

  pub(crate) fn reset(&self) {
    let removed: Vec<Removed<E>> = self.transition(|phase| match phase {
      DirectoryPhase::Pending {
        mut entries,
        observers,
      }
      | DirectoryPhase::Ready {
        mut entries,
        observers,
      } => {
        let removed = remove_all(&mut entries, &observers);
        (DirectoryPhase::Pending { entries, observers }, removed)
      }
      DirectoryPhase::Disposed => (DirectoryPhase::Disposed, Vec::new()),
    });
    for removed in removed {
      removed.finish();
    }
  }

  pub(crate) fn observe(&self, handler: InstanceObserver) -> Result<Disposer, ChordError> {
    let observer = Arc::new(Mutex::new(Observer {
      handler,
      phase: ObserverPhase::Observing(Vec::new()),
    }));
    let starts = self.transition(|phase| match phase {
      DirectoryPhase::Disposed => (
        DirectoryPhase::Disposed,
        Err(ChordError::error("Keyed service directory is disposed")),
      ),
      DirectoryPhase::Pending {
        entries,
        mut observers,
      } => {
        observers.push(Arc::clone(&observer));
        (
          DirectoryPhase::Pending { entries, observers },
          Ok(Vec::new()),
        )
      }
      DirectoryPhase::Ready {
        entries,
        mut observers,
      } => {
        observers.push(Arc::clone(&observer));
        let starts = entries
          .values()
          .filter_map(|entry| start(&observer, entry))
          .collect();
        (DirectoryPhase::Ready { entries, observers }, Ok(starts))
      }
    })?;
    self.run(starts);
    let directory = Arc::downgrade(&self.state);
    Ok(Disposer::new(move || {
      let Some(tasks) = close_observer(&observer) else {
        return;
      };
      cancel_tasks(tasks);
      if let Some(directory) = directory.upgrade() {
        lock(&directory).retain_observer(&observer);
      }
    }))
  }

  pub(crate) fn dispose(&self) {
    let (observers, entries) = self.transition(|phase| match phase {
      DirectoryPhase::Pending { entries, observers }
      | DirectoryPhase::Ready { entries, observers } => (
        DirectoryPhase::Disposed,
        (observers, entries.into_values().collect::<Vec<Arc<E>>>()),
      ),
      DirectoryPhase::Disposed => (DirectoryPhase::Disposed, (Vec::new(), Vec::new())),
    });
    for observer in observers {
      if let Some(tasks) = close_observer(&observer) {
        cancel_tasks(tasks);
      }
    }
    for entry in entries {
      entry.deactivate();
    }
  }

  fn run(&self, starts: Vec<Start>) {
    for Start {
      handler,
      service,
      context,
    } in starts
    {
      let outcome = handler(service, context.clone());
      let report = Arc::clone(&self.report);
      let report_failure = move |error| {
        if !context.aborted() {
          report(error);
        }
      };
      match outcome {
        Outcome::Done => {}
        Outcome::Failed(error) => report_failure(error),
        Outcome::Pending(future) => spawn_detached(async move {
          if let Err(error) = future.await {
            report_failure(error);
          }
        }),
      }
    }
  }
}

impl<E: InstanceDirectoryEntry + 'static> DirectoryPhase<E> {
  fn retain_observer(&mut self, observer: &Arc<Mutex<Observer<E>>>) {
    match self {
      Self::Pending { observers, .. } | Self::Ready { observers, .. } => {
        observers.retain(|candidate| !Arc::ptr_eq(candidate, observer));
      }
      Self::Disposed => {}
    }
  }
}

/// An entry removed under the lock; deactivation and cancellation run
/// after releasing it.
struct Removed<E> {
  entry: Arc<E>,
  cancels: Vec<CancelContext>,
}

impl<E: InstanceDirectoryEntry> Removed<E> {
  fn finish(self) {
    self.entry.deactivate();
    for cancel in self.cancels {
      cancel.cancel(None);
    }
  }
}

fn insert_entry<E: InstanceDirectoryEntry>(
  entries: &mut IndexMap<String, Arc<E>>,
  observers: &[Arc<Mutex<Observer<E>>>],
  entry: &Arc<E>,
  existing: ExistingInstance,
  ready: bool,
) -> Result<(Option<Removed<E>>, Vec<Start>), ChordError> {
  let mut removed = None;
  if let Some(previous) = entries.get(entry.key()).cloned() {
    if matches!(existing, ExistingInstance::Reject) {
      return Err(ChordError::error(format!(
        "Keyed service already has a live instance with key {}",
        entry.key()
      )));
    }
    if previous.generation() == entry.generation() {
      return Err(ChordError::error(
        "Keyed service repeated a live generation",
      ));
    }
    removed = remove_locked(entries, observers, &previous);
  }
  entries.insert(entry.key().to_owned(), Arc::clone(entry));
  let starts = if ready {
    start_all_in(observers, entry)
  } else {
    Vec::new()
  };
  Ok((removed, starts))
}

fn remove_all<E: InstanceDirectoryEntry + 'static>(
  entries: &mut IndexMap<String, Arc<E>>,
  observers: &[Arc<Mutex<Observer<E>>>],
) -> Vec<Removed<E>> {
  let current: Vec<Arc<E>> = entries.values().cloned().collect();
  current
    .iter()
    .filter_map(|entry| remove_locked(entries, observers, entry))
    .collect()
}

fn remove_locked<E: InstanceDirectoryEntry>(
  entries: &mut IndexMap<String, Arc<E>>,
  observers: &[Arc<Mutex<Observer<E>>>],
  entry: &Arc<E>,
) -> Option<Removed<E>> {
  let current = entries.get(entry.key())?;
  if !Arc::ptr_eq(current, entry) {
    return None;
  }
  entries.shift_remove(entry.key());
  let mut cancels = Vec::new();
  for observer in observers {
    let mut guard = lock(observer);
    let phase = std::mem::replace(&mut guard.phase, ObserverPhase::Closed);
    let (next, cancel) = phase.remove(entry);
    guard.phase = next;
    if let Some(cancel) = cancel {
      cancels.push(cancel);
    }
  }
  Some(Removed {
    entry: Arc::clone(entry),
    cancels,
  })
}

fn start_all_in<E: InstanceDirectoryEntry>(
  observers: &[Arc<Mutex<Observer<E>>>],
  entry: &Arc<E>,
) -> Vec<Start> {
  observers
    .iter()
    .filter_map(|observer| start(observer, entry))
    .collect()
}

fn start<E: InstanceDirectoryEntry>(
  observer: &Arc<Mutex<Observer<E>>>,
  entry: &Arc<E>,
) -> Option<Start> {
  let (handler, context) = {
    let mut guard = lock(observer);
    let phase = std::mem::replace(&mut guard.phase, ObserverPhase::Closed);
    let (next, context) = phase.observe(entry);
    guard.phase = next;
    (Arc::clone(&guard.handler), context?)
  };
  Some(Start {
    handler,
    service: entry.service(),
    context,
  })
}

fn cancel_tasks<E>(tasks: Vec<(Arc<E>, CancelContext)>) {
  for (_, cancel) in tasks {
    cancel.cancel(None);
  }
}
