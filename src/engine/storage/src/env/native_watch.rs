#[cfg(target_os = "linux")]
mod inotify;
#[cfg(target_os = "macos")]
mod kqueue;
mod paths;
mod scan;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use eukhe_chord::context::Context;
use futures::future::{self, BoxFuture};
use futures::FutureExt;
use tokio::sync::Notify;
use tokio::task::AbortHandle;

#[cfg(target_os = "linux")]
use self::inotify::Backend;
#[cfg(target_os = "macos")]
use self::kqueue::Backend;
use self::paths::{ancestors_of, compare_utf16, components_below, is_within, join};
use self::scan::{EntryKind, ResolvedTarget, Snapshot};
use super::node_error::uv_code;
use super::{
  FileError, FileErrorCode, FileWatcher, OnWatchChange, WatchChange, WatchMode, WatchTarget,
};

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("native watching supports Linux (inotify) and macOS (kqueue) only");

const DEBOUNCE: Duration = Duration::from_millis(50);
const DEFAULT_POLL_MS: u64 = 2000;
const DEFAULT_MAX_DIRECTORIES: usize = 10_000;
const MAX_SYNC_ROUNDS: usize = 10;

fn watch_mode(polling: bool) -> WatchMode {
  if polling {
    WatchMode::Polling
  } else {
    WatchMode::Native
  }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NativeWatchOptions {
  pub mode: Option<WatchMode>,
  pub poll_interval_ms: Option<u64>,
  pub max_directories: Option<usize>,
}

type HandleId = u64;

#[derive(Clone, Debug)]
enum Listener {
  Directory(String),
  LinkedFile(String),
  #[cfg(target_os = "macos")]
  File {
    directory: String,
    name: String,
  },
}

enum Notice {
  Event {
    listener: Listener,
    filename: Option<String>,
  },
  #[cfg(target_os = "linux")]
  Overflow,
  Broken,
}

type Sink = Arc<dyn Fn(Vec<Notice>) + Send + Sync>;

struct Installed {
  handle: HandleId,
  dev: u64,
  ino: u64,
}

struct Timer {
  cancelled: Arc<AtomicBool>,
  task: AbortHandle,
}

impl Timer {
  fn clear(&self) {
    self.cancelled.store(true, Ordering::SeqCst);
    self.task.abort();
  }

  fn is(&self, cancelled: &Arc<AtomicBool>) -> bool {
    Arc::ptr_eq(&self.cancelled, cancelled)
  }
}

#[derive(Clone, Copy)]
enum TimerAction {
  Flush,
  Poll,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Report {
  Baseline,
  Changes,
}

enum Reconciled {
  Added,
  NothingAdded,
  OutOfWatches,
}

type Running = future::Shared<BoxFuture<'static, ()>>;

struct State {
  watchers: HashMap<String, Installed>,
  events: HashSet<String>,
  snapshot: Snapshot,
  timer: Option<Timer>,
  stray_timers: Vec<Timer>,
  running: Option<Running>,
  dirty: bool,
  closed: bool,
  delivering: usize,
  backend: Backend,
}

impl State {
  fn stop(&mut self) {
    self.closed = true;
    if let Some(timer) = self.timer.take() {
      timer.clear();
    }
    for timer in self.stray_timers.drain(..) {
      timer.clear();
    }
    remove_watchers(&mut self.watchers, &self.backend);
    self.backend.close();
  }
}

fn remove_watchers(watchers: &mut HashMap<String, Installed>, backend: &Backend) {
  for (_, installed) in watchers.drain() {
    backend.remove(installed.handle);
  }
}

struct Shared {
  targets: Vec<ResolvedTarget>,
  on_change: OnWatchChange,
  poll_interval: Duration,
  max_directories: usize,
  polling: AtomicBool,
  idle: Notify,
  state: Mutex<State>,
}

pub(crate) struct NativeFileWatcher {
  shared: Arc<Shared>,
}

impl NativeFileWatcher {
  pub(crate) async fn open(
    targets: &[WatchTarget],
    resolve_path: &(dyn Fn(&str) -> String + Send + Sync),
    on_change: OnWatchChange,
    options: &NativeWatchOptions,
  ) -> Result<NativeFileWatcher, FileError> {
    let resolved: Vec<ResolvedTarget> = targets
      .iter()
      .map(|target| ResolvedTarget {
        path: resolve_path(&target.path),
        recursive: target.recursive,
        hidden: target.exclude.hidden,
        names: target.exclude.names.iter().cloned().collect(),
      })
      .collect();
    let mode = if let Some(mode) = options.mode {
      mode
    } else {
      let paths: Vec<String> = resolved.iter().map(|target| target.path.clone()).collect();
      watch_mode(blocking(move || scan::any_unreliable(&paths)).await)
    };
    let watcher = Self {
      shared: Shared::new(resolved, on_change, mode, options),
    };
    if let Err(error) = watcher.shared.sync(Report::Baseline).await {
      watcher.shared.lock().stop();
      return Err(error);
    }
    watcher.shared.schedule_poll(&mut watcher.shared.lock());
    Ok(watcher)
  }
}

impl FileWatcher for NativeFileWatcher {
  fn mode(&self) -> WatchMode {
    self.shared.mode()
  }

  fn close<'a>(&'a self, _cx: &'a Context) -> BoxFuture<'a, ()> {
    Box::pin(async move {
      let running = {
        let mut state = self.shared.lock();
        if state.closed {
          return;
        }
        state.stop();
        state.running.clone()
      };
      if let Some(running) = running {
        running.await;
      }
      self.shared.deliveries_settled().await;
    })
  }
}

impl Drop for NativeFileWatcher {
  fn drop(&mut self) {
    self.shared.lock().stop();
  }
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
  tokio::task::spawn_blocking(work)
    .await
    .unwrap_or_else(|error| match error.try_into_panic() {
      Ok(payload) => panic::resume_unwind(payload),
      Err(error) => panic!("blocking watch task cancelled: {error}"),
    })
}

impl Shared {
  fn new(
    targets: Vec<ResolvedTarget>,
    on_change: OnWatchChange,
    mode: WatchMode,
    options: &NativeWatchOptions,
  ) -> Arc<Self> {
    Arc::new_cyclic(|weak: &Weak<Self>| {
      let weak = weak.clone();
      let sink: Sink = Arc::new(move |notices| {
        if let Some(shared) = weak.upgrade() {
          shared.notify(notices);
        }
      });
      Self {
        targets,
        on_change,
        poll_interval: Duration::from_millis(options.poll_interval_ms.unwrap_or(DEFAULT_POLL_MS)),
        max_directories: options.max_directories.unwrap_or(DEFAULT_MAX_DIRECTORIES),
        polling: AtomicBool::new(mode == WatchMode::Polling),
        idle: Notify::new(),
        state: Mutex::new(State {
          watchers: HashMap::new(),
          events: HashSet::new(),
          snapshot: Snapshot::new(),
          timer: None,
          stray_timers: Vec::new(),
          running: None,
          dirty: false,
          closed: false,
          delivering: 0,
          backend: Backend::new(sink),
        }),
      }
    })
  }

  fn lock(&self) -> MutexGuard<'_, State> {
    self.state.lock().unwrap_or_else(PoisonError::into_inner)
  }

  fn mode(&self) -> WatchMode {
    watch_mode(self.polling.load(Ordering::SeqCst))
  }

  async fn deliveries_settled(&self) {
    loop {
      let settled = self.idle.notified();
      if self.lock().delivering == 0 {
        return;
      }
      settled.await;
    }
  }

  fn deliver(&self, change: WatchChange) {
    {
      let mut state = self.lock();
      if state.closed {
        return;
      }
      state.delivering += 1;
    }
    let _ = panic::catch_unwind(AssertUnwindSafe(|| (self.on_change)(change)));
    let mut state = self.lock();
    state.delivering -= 1;
    if state.delivering == 0 {
      self.idle.notify_waiters();
    }
  }

  fn schedule_poll(self: &Arc<Self>, state: &mut State) {
    if state.closed || !self.polling.load(Ordering::SeqCst) {
      return;
    }
    let timer = self.start_timer(self.poll_interval, TimerAction::Poll);
    if let Some(previous) = state.timer.replace(timer) {
      state.stray_timers.push(previous);
    }
  }

  fn schedule_flush(self: &Arc<Self>, state: &mut State) {
    if state.timer.is_some() {
      return;
    }
    state.timer = Some(self.start_timer(DEBOUNCE, TimerAction::Flush));
  }

  fn start_timer(self: &Arc<Self>, delay: Duration, action: TimerAction) -> Timer {
    let cancelled = Arc::new(AtomicBool::new(false));
    let shared = Arc::clone(self);
    let fired = Arc::clone(&cancelled);
    let task = tokio::spawn(async move {
      tokio::time::sleep(delay).await;
      {
        let mut state = shared.lock();
        if fired.load(Ordering::SeqCst) {
          return;
        }
        state.stray_timers.retain(|timer| !timer.is(&fired));
        if let Some(current) = state.timer.take() {
          if !current.is(&fired) {
            state.stray_timers.push(current);
          }
        }
      }
      match action {
        TimerAction::Flush => drop(shared.flush()),
        TimerAction::Poll => {
          shared.flush().await;
          shared.schedule_poll(&mut shared.lock());
        }
      }
    });
    Timer {
      cancelled,
      task: task.abort_handle(),
    }
  }

  fn flush(self: &Arc<Self>) -> Running {
    let mut state = self.lock();
    if let Some(running) = state.running.clone() {
      state.dirty = true;
      return running;
    }
    let running = Arc::clone(self).run_flush().boxed().shared();
    state.running = Some(running.clone());
    drop(state);
    tokio::spawn(running.clone());
    running
  }

  async fn run_flush(self: Arc<Self>) {
    if let Err(error) = self.flush_rounds().await {
      let code = if error.code == FileErrorCode::PermissionDenied {
        FileErrorCode::PermissionDenied
      } else {
        FileErrorCode::Invalid
      };
      self.deliver(WatchChange::Error(FileError::new(
        code,
        error.message,
        None,
      )));
      self.lock().stop();
    }
    self.lock().running = None;
  }

  async fn flush_rounds(self: &Arc<Self>) -> Result<(), FileError> {
    loop {
      let events = {
        let mut state = self.lock();
        state.dirty = false;
        std::mem::take(&mut state.events)
      };
      let mut changed = self.sync(Report::Changes).await?;
      changed.extend(events);
      if !changed.is_empty() {
        let mut paths: Vec<String> = changed.into_iter().collect();
        paths.sort_by(|left, right| compare_utf16(left, right));
        self.deliver(WatchChange::Paths(paths));
      }
      let state = self.lock();
      if !state.dirty || state.closed {
        return Ok(());
      }
    }
  }

  async fn sync(self: &Arc<Self>, mut report: Report) -> Result<HashSet<String>, FileError> {
    let mut changed = HashSet::new();
    for _ in 0..MAX_SYNC_ROUNDS {
      if self.lock().closed {
        break;
      }
      let shared = Arc::clone(self);
      let scan =
        blocking(move || scan::scan(&shared.targets, &shared.polling, shared.max_directories))
          .await?;
      let mut state = self.lock();
      if state.closed {
        break;
      }
      if report == Report::Changes {
        changed.extend(
          diff(&state.snapshot, &scan.snapshot)
            .into_iter()
            .map(|path| self.reported(path)),
        );
      }
      state.snapshot = scan.snapshot;
      if self.polling.load(Ordering::SeqCst) {
        break;
      }
      match self.reconcile_watchers(&mut state, &scan.linked_files) {
        Reconciled::Added => {}
        Reconciled::NothingAdded => break,
        Reconciled::OutOfWatches => {
          drop(state);
          self.switch_to_polling();
          break;
        }
      }
      report = Report::Changes;
    }
    Ok(changed)
  }

  fn reported(&self, path: &str) -> String {
    if self
      .targets
      .iter()
      .any(|target| is_within(path, &target.path))
    {
      return path.to_owned();
    }
    self
      .targets
      .iter()
      .find(|target| is_within(&target.path, path))
      .map_or_else(|| path.to_owned(), |target| target.path.clone())
  }

  fn reconcile_watchers(&self, state: &mut State, linked_files: &[String]) -> Reconciled {
    let State {
      snapshot,
      watchers,
      backend,
      ..
    } = state;
    let mut wanted: Vec<(String, Listener)> = Vec::new();
    let mut wanted_paths: HashSet<String> = HashSet::new();
    let mut want = |path: &str, listener: Listener| {
      if wanted_paths.insert(path.to_owned()) {
        wanted.push((path.to_owned(), listener));
      }
    };
    for path in linked_files {
      want(path, Listener::LinkedFile(path.clone()));
    }
    let is_directory = |path: &str| {
      snapshot
        .get(path)
        .is_some_and(|entry| entry.kind == EntryKind::Directory)
    };
    for target in &self.targets {
      ancestors_of(&target.path)
        .into_iter()
        .filter(|ancestor| is_directory(ancestor))
        .for_each(|ancestor| {
          want(&ancestor, Listener::Directory(ancestor.clone()));
        });
      if !is_directory(&target.path) {
        continue;
      }
      want(&target.path, Listener::Directory(target.path.clone()));
      if target.recursive {
        snapshot
          .iter()
          .filter(|(path, entry)| {
            entry.kind == EntryKind::Directory
              && path.as_str() != target.path
              && is_within(path.as_str(), &target.path)
          })
          .for_each(|(path, _)| {
            want(path.as_str(), Listener::Directory(path.clone()));
          });
      }
    }
    #[cfg(target_os = "macos")]
    for target in &self.targets {
      for (path, entry) in snapshot.iter() {
        if entry.kind == EntryKind::File && is_within(path, &target.path) {
          let listener = Listener::File {
            directory: paths::dirname(path).to_owned(),
            name: paths::basename(path).to_owned(),
          };
          want(path, listener);
        }
      }
    }
    watchers.retain(|path, installed| {
      let keep = wanted_paths.contains(path)
        && snapshot
          .get(path)
          .is_some_and(|entry| entry.dev == installed.dev && entry.ino == installed.ino);
      if !keep {
        backend.remove(installed.handle);
      }
      keep
    });
    let mut added = false;
    for (path, listener) in wanted {
      let Some(entry) = snapshot.get(&path) else {
        continue;
      };
      if watchers.contains_key(&path) {
        continue;
      }
      match backend.add(&path, listener) {
        Ok(handle) => {
          watchers.insert(
            path,
            Installed {
              handle,
              dev: entry.dev,
              ino: entry.ino,
            },
          );
          added = true;
        }
        Err(error) => {
          if !matches!(uv_code(&error), "ENOENT" | "EACCES" | "EPERM") {
            return Reconciled::OutOfWatches;
          }
        }
      }
    }
    if added {
      Reconciled::Added
    } else {
      Reconciled::NothingAdded
    }
  }

  fn switch_to_polling(self: &Arc<Self>) {
    {
      let mut state = self.lock();
      if self.polling.swap(true, Ordering::SeqCst) {
        return;
      }
      let State {
        watchers, backend, ..
      } = &mut *state;
      remove_watchers(watchers, backend);
    }
    self.deliver(WatchChange::Overflow);
    let mut state = self.lock();
    if let Some(timer) = state.timer.take() {
      timer.clear();
    }
    self.schedule_poll(&mut state);
  }

  fn notify(self: &Arc<Self>, notices: Vec<Notice>) {
    for notice in notices {
      let mut state = self.lock();
      if state.closed {
        return;
      }
      match notice {
        Notice::Event { listener, filename } => match listener {
          Listener::Directory(path) => {
            self.on_event(&mut state, &path, filename.as_deref());
          }
          Listener::LinkedFile(target) => {
            self.on_linked_file_event(&mut state, target);
          }
          #[cfg(target_os = "macos")]
          Listener::File { directory, name } => {
            self.on_event(&mut state, &directory, Some(&name));
          }
        },
        #[cfg(target_os = "linux")]
        Notice::Overflow => self.schedule_flush(&mut state),
        Notice::Broken => {
          drop(state);
          self.switch_to_polling();
        }
      }
    }
  }

  fn on_event(self: &Arc<Self>, state: &mut State, directory: &str, filename: Option<&str>) {
    let path = if let Some(name) = filename {
      join(directory, name)
    } else {
      directory.to_owned()
    };
    let relevant = self.in_scope(&path);
    if relevant {
      state.events.insert(self.reported(&path));
    }
    if relevant || filename.is_none() {
      self.schedule_flush(state);
    }
  }

  fn on_linked_file_event(self: &Arc<Self>, state: &mut State, target: String) {
    state.events.insert(target);
    self.schedule_flush(state);
  }

  fn in_scope(&self, path: &str) -> bool {
    for target in &self.targets {
      if is_within(&target.path, path) {
        return true;
      }
      if !is_within(path, &target.path) {
        continue;
      }
      let components = components_below(&target.path, path);
      if !target.recursive && components.len() > 1 {
        continue;
      }
      if components.iter().any(|name| target.excluded(name)) {
        continue;
      }
      return true;
    }
    false
  }
}

fn diff<'a>(previous: &'a Snapshot, next: &'a Snapshot) -> Vec<&'a str> {
  let mut changed = Vec::new();
  changed.extend(
    next
      .iter()
      .filter_map(|(path, entry)| (previous.get(path) != Some(entry)).then_some(path.as_str())),
  );
  changed.extend(
    previous
      .keys()
      .filter(|path| !next.contains_key(*path))
      .map(String::as_str),
  );
  changed
}
