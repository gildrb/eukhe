use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_bend::rules::bound;
use eukhe_types::output::{DEFAULT_MAX_BYTES, DEFAULT_MAX_LINES};
use futures::future::BoxFuture;
use tokio::sync::{oneshot, Notify};
use tokio::time::{Duration, Instant};

use crate::env::{ShellOutputSkip, Utf8Decoder};
use crate::harness::types::{OutputRetain, ToolOutputChunk};
use crate::session::SessionError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputLimits {
  pub max_bytes: usize,
  pub max_lines: usize,
  pub retain: OutputRetain,
}

#[expect(
  clippy::cast_possible_truncation,
  reason = "the default bound is 50 KiB and 2000 lines"
)]
impl Default for OutputLimits {
  fn default() -> Self {
    Self {
      max_bytes: DEFAULT_MAX_BYTES as usize,
      max_lines: DEFAULT_MAX_LINES as usize,
      retain: OutputRetain::Head,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Truncation {
  On(OutputLimits),
  Off,
}

impl Default for Truncation {
  fn default() -> Self {
    Self::On(OutputLimits::default())
  }
}

impl Truncation {
  #[must_use]
  pub fn max_bytes(self) -> Option<usize> {
    self.limits().map(|limits| limits.max_bytes)
  }

  #[must_use]
  pub fn limits(self) -> Option<OutputLimits> {
    match self {
      Self::On(limits) => Some(limits),
      Self::Off => None,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundedOutput {
  pub text: String,
  pub dropped_bytes: usize,
  pub dropped_lines: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputSlice {
  pub text: String,
  pub bytes: usize,
  pub dropped_bytes: usize,
  pub dropped_lines: usize,
}

fn is_invalid_output(c: char) -> bool {
  matches!(c, '\x00'..='\x08' | '\x0b'..='\x1f' | '\u{fff9}'..='\u{fffb}')
}

#[must_use]
pub fn sanitize_output(text: &str) -> String {
  text.chars().filter(|&c| !is_invalid_output(c)).collect()
}

fn cap_of(limits: &OutputLimits) -> bound::Cap {
  bound::Cap {
    bytes: limits.max_bytes,
    lines: limits.max_lines,
    tail: limits.retain == OutputRetain::Tail,
  }
}

#[must_use]
pub fn bound_output(text: &str, limits: &OutputLimits) -> OutputSlice {
  let window = bound::slice(text, cap_of(limits));
  let kept = &text[window.from..window.to];
  OutputSlice {
    text: kept.to_owned(),
    bytes: kept.len(),
    dropped_bytes: window.dropped_bytes,
    dropped_lines: window.dropped_lines,
  }
}

#[derive(Debug)]
pub struct OutputBuffer {
  bound: Option<bound::Stream>,
  decoder: Utf8Decoder,
  started: bool,
  stored: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PushError {
  #[error("Skipped output requires tail retention")]
  SkipRequiresTail,
  #[error(transparent)]
  TooLarge(#[from] bound::StreamError),
}

impl OutputBuffer {
  #[must_use]
  pub fn new(truncation: Truncation) -> Self {
    Self {
      bound: truncation
        .limits()
        .map(|limits| bound::Stream::open(cap_of(&limits))),
      decoder: Utf8Decoder::new(),
      started: false,
      stored: String::new(),
    }
  }

  #[cfg(test)]
  #[must_use]
  pub fn stored_bytes(&self) -> usize {
    self.stored.len()
  }

  /// # Errors
  pub fn push(
    &mut self,
    chunk: ToolOutputChunk<'_>,
    skipped: Option<&ShellOutputSkip>,
  ) -> Result<bool, PushError> {
    let is_text = matches!(chunk, ToolOutputChunk::Text(_));
    let pending = if is_text || skipped.is_some() {
      self.decoder.finish()
    } else {
      String::new()
    };
    let mut text = match chunk {
      ToolOutputChunk::Text(text) => text.to_owned(),
      ToolOutputChunk::Bytes(bytes) => self.decoder.decode_chunk(bytes),
    };
    let first = !self.started && pending.is_empty() && skipped.is_none();
    self.started |= !pending.is_empty() || !text.is_empty() || skipped.is_some();
    if first && !is_text && text.starts_with('\u{feff}') {
      text.drain(..'\u{feff}'.len_utf8());
    }
    let Some(skipped) = skipped else {
      return self.accept(&(pending + &text)).map_err(PushError::from);
    };
    let Some(bound) = self.bound.as_mut().filter(|bound| bound.takes_skips()) else {
      return Err(PushError::SkipRequiresTail);
    };
    let _accepted = Self::take(bound, &mut self.stored, &pending)?;
    if bound.skip(skipped.bytes, skipped.newlines, !skipped.ends_with_newline)? {
      self.stored.clear();
    }
    let _accepted = Self::take(bound, &mut self.stored, &text)?;
    Ok(true)
  }

  /// # Errors
  pub fn end(&mut self) -> Result<(), bound::StreamError> {
    let text = self.decoder.finish();
    self.accept(&text)?;
    Ok(())
  }

  fn accept(&mut self, text: &str) -> Result<bool, bound::StreamError> {
    if let Some(bound) = &mut self.bound {
      return Self::take(bound, &mut self.stored, text);
    }
    self.stored.push_str(text);
    Ok(!text.is_empty())
  }

  fn take(
    bound: &mut bound::Stream,
    stored: &mut String,
    text: &str,
  ) -> Result<bool, bound::StreamError> {
    if text.is_empty() {
      return Ok(false);
    }
    let newlines = count_newlines(text);
    match bound.out(text.len(), newlines, !text.ends_with('\n'))? {
      bound::Act::Drop => {}
      bound::Act::Store => stored.push_str(text),
      bound::Act::Trim => {
        stored.push_str(text);
        let cut = bound.look(stored).cut;
        stored.drain(..cut);
      }
    }
    Ok(true)
  }

  pub fn snapshot(&mut self) -> BoundedOutput {
    let Some(bound) = &mut self.bound else {
      return BoundedOutput {
        text: sanitize_output(&self.stored),
        dropped_bytes: 0,
        dropped_lines: 0,
      };
    };
    let look = bound.look(&self.stored);
    let text = sanitize_output(&self.stored[look.from..look.to]);
    self.stored.drain(..look.cut);
    BoundedOutput {
      text,
      dropped_bytes: look.dropped_bytes,
      dropped_lines: look.dropped_lines,
    }
  }
}

fn count_newlines(text: &str) -> usize {
  text.bytes().filter(|&b| b == b'\n').count()
}

pub const PROGRESS_BYTES_PER_SECOND: f64 = 100.0 * 1024.0;

pub type ProgressWrite =
  Box<dyn Fn() -> BoxFuture<'static, Result<usize, SessionError>> + Send + Sync>;

pub type ProgressWaiter = oneshot::Sender<Result<(), SessionError>>;

#[derive(Default)]
struct ProgressState {
  waiters: Vec<ProgressWaiter>,
  timer: Option<tokio::task::JoinHandle<()>>,
  in_flight: bool,
  next_at: Option<Instant>,
  dirty: bool,
  stopped: bool,
}

struct ProgressInner {
  write: ProgressWrite,
  on_error: Box<dyn Fn(SessionError) + Send + Sync>,
  min_interval_ms: f64,
  state: Mutex<ProgressState>,
  settled: Notify,
}

#[derive(Clone)]
pub struct Progress {
  inner: Arc<ProgressInner>,
}

impl Progress {
  pub fn new(
    write: ProgressWrite,
    on_error: Box<dyn Fn(SessionError) + Send + Sync>,
    min_interval_ms: f64,
  ) -> Self {
    Self {
      inner: Arc::new(ProgressInner {
        write,
        on_error,
        min_interval_ms,
        state: Mutex::default(),
        settled: Notify::new(),
      }),
    }
  }

  fn lock(&self) -> std::sync::MutexGuard<'_, ProgressState> {
    self
      .inner
      .state
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
  }

  pub fn mark(&self) {
    self.lock().dirty = true;
    self.schedule();
  }

  pub fn mark_and_wait(&self) -> impl Future<Output = Result<(), SessionError>> + Send {
    let (sender, receiver) = oneshot::channel();
    self.lock().waiters.push(sender);
    self.mark();
    async move { receiver.await.unwrap_or(Ok(())) }
  }

  pub async fn stop(&self) -> Vec<ProgressWaiter> {
    {
      let mut state = self.lock();
      state.stopped = true;
      if let Some(timer) = state.timer.take() {
        timer.abort();
      }
    }
    loop {
      let notified = self.inner.settled.notified();
      tokio::pin!(notified);
      notified.as_mut().enable();
      if !self.lock().in_flight {
        break;
      }
      notified.await;
    }
    std::mem::take(&mut self.lock().waiters)
  }

  fn schedule(&self) {
    let wait = {
      let state = self.lock();
      if state.stopped || state.timer.is_some() || state.in_flight {
        return;
      }
      state
        .next_at
        .and_then(|at| at.checked_duration_since(Instant::now()))
        .filter(|wait| !wait.is_zero())
    };
    let Some(wait) = wait else {
      self.flush();
      return;
    };
    let progress = self.clone();
    let mut state = self.lock();
    state.timer = Some(tokio::spawn(async move {
      tokio::time::sleep(wait).await;
      progress.lock().timer = None;
      progress.flush();
    }));
  }

  fn flush(&self) {
    let waiters = {
      let mut state = self.lock();
      if state.stopped || !state.dirty {
        return;
      }
      state.dirty = false;
      state.in_flight = true;
      std::mem::take(&mut state.waiters)
    };
    let started = Instant::now();
    let write = (self.inner.write)();
    let progress = self.clone();
    tokio::spawn(async move {
      let result = write.await;
      let min = progress.inner.min_interval_ms;
      #[allow(clippy::cast_precision_loss)]
      let pause = result.as_ref().map_or(min, |&bytes| {
        min.max(bytes as f64 * 1000.0 / PROGRESS_BYTES_PER_SECOND)
      });
      progress.lock().next_at = Some(started + duration_ms(pause));
      let settlement = result.map(|_| ());
      for waiter in waiters {
        let _ = waiter.send(settlement.clone());
      }
      if let Err(error) = settlement {
        (progress.inner.on_error)(error);
      }
      let dirty = {
        let mut state = progress.lock();
        state.in_flight = false;
        state.dirty
      };
      progress.inner.settled.notify_waiters();
      if dirty {
        progress.schedule();
      }
    });
  }
}

fn duration_ms(ms: f64) -> Duration {
  Duration::from_secs_f64(ms.max(0.0) / 1000.0)
}

#[cfg(test)]
mod tests;
