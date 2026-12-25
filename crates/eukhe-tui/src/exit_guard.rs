use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossterm::event::KeyEvent;

pub(crate) const CTRL_C_WINDOW_MS: u64 = 2_000;
pub(crate) const FORCE_QUIT_AFTER_MS: u64 = 1_500;
const EXIT_PROGRESS_GRACE_MS: u64 = 500;
const WATCHDOG_POLL_MS: u64 = 25;
const WATCHDOG_THREAD_NAME: &str = "tui-exit-watchdog";

static LAST_EXIT_PROGRESS: Mutex<Option<Instant>> = Mutex::new(None);

pub fn note_exit_progress() {
  if let Ok(mut last) = LAST_EXIT_PROGRESS.lock() {
    *last = Some(Instant::now());
  }
}

fn force_quit_due(now: Instant, deadline: Instant, last_progress: Option<Instant>) -> bool {
  now >= deadline
    && last_progress
      .is_none_or(|last| now.duration_since(last) > Duration::from_millis(EXIT_PROGRESS_GRACE_MS))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CtrlCDecision {
  Record,
  ArmForceQuit,
}

fn classify_pair(prev_ms: u64, now_ms: u64) -> CtrlCDecision {
  if prev_ms == 0 || now_ms.saturating_sub(prev_ms) > CTRL_C_WINDOW_MS {
    CtrlCDecision::Record
  } else {
    CtrlCDecision::ArmForceQuit
  }
}

struct GuardState {
  base: Instant,
  force_deadline_ms: AtomicU64,
  last_ctrl_c_ms: AtomicU64,
  observed_ctrl_c: AtomicU64,
  handled_ctrl_c: AtomicU64,
  settled: AtomicBool,
  watchdog_spawned: AtomicBool,
}

#[derive(Clone)]
pub(crate) struct ExitGuard {
  state: Arc<GuardState>,
}

impl Default for ExitGuard {
  fn default() -> Self {
    Self::new()
  }
}

impl ExitGuard {
  pub(crate) fn new() -> Self {
    ExitGuard {
      state: Arc::new(GuardState {
        base: Instant::now(),
        force_deadline_ms: AtomicU64::new(u64::MAX),
        last_ctrl_c_ms: AtomicU64::new(0),
        observed_ctrl_c: AtomicU64::new(0),
        handled_ctrl_c: AtomicU64::new(0),
        settled: AtomicBool::new(false),
        watchdog_spawned: AtomicBool::new(false),
      }),
    }
  }

  fn ms(&self, at: Instant) -> u64 {
    at.checked_duration_since(self.state.base)
      .map_or(1, |elapsed| elapsed.as_millis() as u64 + 1)
  }

  pub(crate) fn observe_key(&self, key: &KeyEvent) {
    if crate::keys::key_event_to_id(key).as_deref() != Some("ctrl+c") {
      return;
    }
    self.state.observed_ctrl_c.fetch_add(1, Ordering::SeqCst);
    let now_ms = self.ms(Instant::now());
    let prev_ms = self.state.last_ctrl_c_ms.swap(now_ms, Ordering::SeqCst);
    if classify_pair(prev_ms, now_ms) == CtrlCDecision::ArmForceQuit {
      self.arm(now_ms + FORCE_QUIT_AFTER_MS);
    }
  }

  pub(crate) fn note_ctrl_c_handled(&self) {
    let handled = self.state.handled_ctrl_c.fetch_add(1, Ordering::SeqCst) + 1;
    if handled >= self.state.observed_ctrl_c.load(Ordering::SeqCst) {
      self.disarm();
    }
  }

  pub(crate) fn arm_for_exit(&self) {
    let now_ms = self.ms(Instant::now());
    self.arm(now_ms + FORCE_QUIT_AFTER_MS);
  }

  fn arm(&self, deadline_ms: u64) {
    let mut current = self.state.force_deadline_ms.load(Ordering::SeqCst);
    while deadline_ms < current {
      if let Err(actual) = self.state.force_deadline_ms.compare_exchange(
        current,
        deadline_ms,
        Ordering::SeqCst,
        Ordering::SeqCst,
      ) {
        current = actual;
      } else {
        break;
      }
    }
    if !self.state.watchdog_spawned.swap(true, Ordering::SeqCst) {
      spawn_watchdog(&Arc::clone(&self.state));
    }
  }

  fn disarm(&self) {
    self
      .state
      .force_deadline_ms
      .store(u64::MAX, Ordering::SeqCst);
  }

  pub(crate) fn cancel(&self) {
    self.state.settled.store(true, Ordering::SeqCst);
    self.disarm();
  }
}

fn spawn_watchdog(state: &Arc<GuardState>) {
  let thread_state = Arc::clone(state);
  let spawned = std::thread::Builder::new()
    .name(WATCHDOG_THREAD_NAME.to_string())
    .spawn(move || loop {
      if thread_state.settled.load(Ordering::Acquire) {
        return;
      }
      let deadline_ms = thread_state.force_deadline_ms.load(Ordering::SeqCst);
      if deadline_ms == u64::MAX {
        std::thread::sleep(Duration::from_millis(WATCHDOG_POLL_MS));
        continue;
      }
      let deadline = thread_state.base + Duration::from_millis(deadline_ms);
      let now = Instant::now();
      if now >= deadline {
        let last_progress = LAST_EXIT_PROGRESS.lock().ok().and_then(|last| *last);
        if force_quit_due(now, deadline, last_progress) {
          force_quit();
        }
        std::thread::sleep(Duration::from_millis(WATCHDOG_POLL_MS));
        continue;
      }
      std::thread::sleep((deadline - now).min(Duration::from_millis(WATCHDOG_POLL_MS)));
    });
  if spawned.is_err() {
    state.watchdog_spawned.store(false, Ordering::SeqCst);
  }
}

fn force_quit() -> ! {
  crate::exit_restore::restore_terminal();
  eprintln!("Eukhe: shutdown stalled; forced exit.");
  std::process::exit(0)
}

#[cfg(test)]
#[path = "exit_guard_tests.rs"]
mod tests;
