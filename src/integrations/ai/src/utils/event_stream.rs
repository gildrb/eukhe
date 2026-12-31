use std::collections::VecDeque;
use std::fmt;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::task::{Context as TaskContext, Poll, Waker};
use std::time::{Duration, Instant};

use eukhe_chord::context::{AbortController, AbortSignal};
use futures::Stream;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use eukhe_types::pi_ai::{
  AssistantMessage, AssistantMessageEvent, Partial, ResponseTiming, StreamingPartial,
};

mod backlog;

use backlog::{Backlog, BufferedEvent};

type Completion<T, R> = Box<dyn Fn(&T) -> Option<R> + Send + Sync>;

enum Delivery<T> {
  Waiting(Waker),
  Ready(Option<T>),
}

struct Waiter<T> {
  delivery: Mutex<Delivery<T>>,
}

impl<T> Waiter<T> {
  fn deliver(&self, value: Option<T>) -> Option<Waker> {
    let previous = std::mem::replace(
      &mut *self.delivery.lock().unwrap_or_else(PoisonError::into_inner),
      Delivery::Ready(value),
    );
    if let Delivery::Waiting(waker) = previous {
      Some(waker)
    } else {
      None
    }
  }
}

struct State<T> {
  queue: Backlog<T>,
  waiting: VecDeque<Arc<Waiter<T>>>,
  done: bool,
  discard: bool,
}

impl<T> State<T> {
  fn release_drained_queue(&mut self) {
    if self.done && self.queue.len() == 0 {
      self.queue.discard();
    }
  }
}

struct Inner<T, R> {
  state: Mutex<State<T>>,
  result: OnceLock<R>,
  resolved: Notify,
  completion: Completion<T, R>,
  dropped: OnceLock<CancellationToken>,
}

impl<T, R> Inner<T, R> {
  fn lock(&self) -> std::sync::MutexGuard<'_, State<T>> {
    self.state.lock().unwrap_or_else(PoisonError::into_inner)
  }

  fn finish(&self, mut state: std::sync::MutexGuard<'_, State<T>>, wake: Option<Waker>) {
    state.done = true;
    state.release_drained_queue();
    let waiting = std::mem::take(&mut state.waiting);
    drop(state);
    if self.result.get().is_some() {
      self.resolved.notify_waiters();
    }
    if let Some(waker) = wake {
      waker.wake();
    }
    for waiter in waiting {
      if let Some(waker) = waiter.deliver(None) {
        waker.wake();
      }
    }
  }
}

impl<T, R> Drop for Inner<T, R> {
  fn drop(&mut self) {
    if let Some(dropped) = self.dropped.get() {
      dropped.cancel();
    }
  }
}

pub struct EventStream<T, R = T> {
  inner: Arc<Inner<T, R>>,
}

impl<T, R> Clone for EventStream<T, R> {
  fn clone(&self) -> Self {
    Self {
      inner: Arc::clone(&self.inner),
    }
  }
}

impl<T, R> fmt::Debug for EventStream<T, R> {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    let state = self.inner.lock();
    formatter
      .debug_struct("EventStream")
      .field("queued", &state.queue.len())
      .field("waiting", &state.waiting.len())
      .field("done", &state.done)
      .finish()
  }
}

impl<T: Send + 'static, R: Clone + Send + Sync + 'static> EventStream<T, R> {
  pub fn new(
    is_complete: impl Fn(&T) -> bool + Send + Sync + 'static,
    extract_result: impl Fn(&T) -> R + Send + Sync + 'static,
  ) -> Self {
    Self::with_completion::<T>(move |event| is_complete(event).then(|| extract_result(event)))
  }

  fn with_completion<Q>(completion: impl Fn(&T) -> Option<R> + Send + Sync + 'static) -> Self
  where
    Q: From<T> + Into<T> + Send + 'static,
  {
    Self {
      inner: Arc::new(Inner {
        state: Mutex::new(State {
          queue: Backlog::new::<Q>(),
          waiting: VecDeque::new(),
          done: false,
          discard: false,
        }),
        result: OnceLock::new(),
        resolved: Notify::new(),
        completion: Box::new(completion),
        dropped: OnceLock::new(),
      }),
    }
  }

  pub fn push(&self, event: T) {
    self.push_or(event, drop);
  }

  fn push_or(&self, event: T, closed: impl FnOnce(T)) {
    let mut state = self.inner.lock();
    if state.done {
      drop(state);
      return closed(event);
    }
    let resolved =
      (self.inner.completion)(&event).is_some_and(|result| self.inner.result.set(result).is_ok());
    let wake = if let Some(waiter) = state.waiting.pop_front() {
      waiter.deliver(Some(event))
    } else {
      if !state.discard {
        state.queue.push_back(event);
      }
      None
    };
    if resolved {
      return self.inner.finish(state, wake);
    }
    drop(state);
    if let Some(waker) = wake {
      waker.wake();
    }
  }

  pub fn end(&self, result: Option<R>) {
    let state = self.inner.lock();
    if let Some(result) = result {
      let _ = self.inner.result.set(result);
    }
    self.inner.finish(state, /*wake*/ None);
  }

  #[must_use]
  pub fn events(&self) -> EventStreamIter<T, R> {
    EventStreamIter {
      stream: self.clone(),
      waiter: None,
    }
  }

  pub async fn result(&self) -> R {
    loop {
      let notified = self.inner.resolved.notified();
      if let Some(result) = self.inner.result.get() {
        return result.clone();
      }
      notified.await;
    }
  }

  pub async fn into_result(self) -> R {
    {
      let mut state = self.inner.lock();
      state.discard = true;
      state.queue.discard();
    }
    self.result().await
  }
}

pub struct EventStreamIter<T, R> {
  stream: EventStream<T, R>,
  waiter: Option<Arc<Waiter<T>>>,
}

impl<T, R> Unpin for EventStreamIter<T, R> {}

impl<T, R> Stream for EventStreamIter<T, R> {
  type Item = T;

  fn poll_next(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Option<T>> {
    let this = self.get_mut();
    if let Some(waiter) = &this.waiter {
      let mut delivery = waiter
        .delivery
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
      match &mut *delivery {
        Delivery::Waiting(waker) => {
          waker.clone_from(cx.waker());
          return Poll::Pending;
        }
        Delivery::Ready(value) => {
          let value = value.take();
          drop(delivery);
          this.waiter = None;
          return Poll::Ready(value);
        }
      }
    }
    let mut state = this.stream.inner.lock();
    if let Some(event) = state.queue.pop_front() {
      state.release_drained_queue();
      return Poll::Ready(Some(event));
    }
    if state.done {
      return Poll::Ready(None);
    }
    let waiter = Arc::new(Waiter {
      delivery: Mutex::new(Delivery::Waiting(cx.waker().clone())),
    });
    state.waiting.push_back(Arc::clone(&waiter));
    drop(state);
    this.waiter = Some(waiter);
    Poll::Pending
  }
}

impl<T, R> Drop for EventStreamIter<T, R> {
  fn drop(&mut self) {
    let Some(waiter) = self.waiter.take() else {
      return;
    };
    let mut state = self.stream.inner.lock();
    let delivery = &mut *waiter
      .delivery
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
    match delivery {
      Delivery::Waiting(_) => state.waiting.retain(|queued| !Arc::ptr_eq(queued, &waiter)),
      Delivery::Ready(value) => {
        let Some(event) = value.take() else {
          return;
        };
        let Some(next) = state.waiting.pop_front() else {
          state.queue.push_front(event);
          return;
        };
        let wake = next.deliver(Some(event));
        drop(state);
        if let Some(waker) = wake {
          waker.wake();
        }
      }
    }
  }
}

#[derive(Clone, Debug)]
pub struct AssistantMessageEventStream {
  inner: EventStream<AssistantMessageEvent, AssistantMessage>,
  partial: Arc<OnceLock<Partial>>,
  started_at: u64,
  started_at_monotonic: Instant,
  marks: Arc<Mutex<StreamMarks>>,
}

#[derive(Clone, Debug)]
pub struct WeakAssistantMessageEventStream {
  inner: Weak<Inner<AssistantMessageEvent, AssistantMessage>>,
  dropped: CancellationToken,
  partial: Arc<OnceLock<Partial>>,
  started_at: u64,
  started_at_monotonic: Instant,
  marks: Arc<Mutex<StreamMarks>>,
}

#[derive(Debug)]
pub struct StreamCancellation {
  controller: AbortController,
  signal: AbortSignal,
  #[expect(
    dead_code,
    reason = "retains cancellation propagation through combined signals"
  )]
  parent: Option<AbortSignal>,
}

impl StreamCancellation {
  #[must_use]
  pub fn new(parent: Option<AbortSignal>) -> Self {
    let controller = AbortController::new();
    let signal = if let Some(parent) = &parent {
      AbortSignal::any(&[parent.clone(), controller.signal()])
    } else {
      controller.signal()
    };
    Self {
      controller,
      signal,
      parent,
    }
  }

  #[must_use]
  pub fn signal(&self) -> &AbortSignal {
    &self.signal
  }

  pub fn cancel(&self) {
    self.controller.abort(None);
  }
}

impl Drop for StreamCancellation {
  fn drop(&mut self) {
    self.cancel();
  }
}

impl WeakAssistantMessageEventStream {
  #[must_use]
  pub fn upgrade(&self) -> Option<AssistantMessageEventStream> {
    Some(AssistantMessageEventStream {
      inner: EventStream {
        inner: self.inner.upgrade()?,
      },
      partial: Arc::clone(&self.partial),
      started_at: self.started_at,
      started_at_monotonic: self.started_at_monotonic,
      marks: Arc::clone(&self.marks),
    })
  }

  pub async fn closed(&self) {
    self.dropped.cancelled().await;
  }

  #[must_use]
  pub fn is_closed(&self) -> bool {
    self.inner.strong_count() == 0
  }

  pub fn push(&self, event: AssistantMessageEvent) {
    if let Some(stream) = self.upgrade() {
      stream.push(event);
    }
  }

  pub fn end(&self, result: Option<AssistantMessage>) {
    if let Some(stream) = self.upgrade() {
      stream.end(result);
    }
  }

  pub(crate) fn push_with_result(&self, event: AssistantMessageEvent) {
    if let Some(stream) = self.upgrade() {
      stream.push_with_result(event);
    }
  }
}

#[derive(Debug, Default)]
struct StreamMarks {
  first_byte: Option<Duration>,
  first_token: Option<Duration>,
  last_token: Option<Duration>,
}

impl Default for AssistantMessageEventStream {
  fn default() -> Self {
    Self::new()
  }
}

impl AssistantMessageEventStream {
  #[must_use]
  pub fn new() -> Self {
    let started_at = crate::utils::now_ms();
    let started_at_monotonic = Instant::now();
    Self {
      inner: EventStream::with_completion::<BufferedEvent>(|event: &AssistantMessageEvent| {
        event.terminal_message().cloned()
      }),
      partial: Arc::new(OnceLock::new()),
      started_at,
      started_at_monotonic,
      marks: Arc::new(Mutex::new(StreamMarks::default())),
    }
  }

  #[must_use]
  pub fn downgrade(&self) -> WeakAssistantMessageEventStream {
    WeakAssistantMessageEventStream {
      inner: Arc::downgrade(&self.inner.inner),
      dropped: self
        .inner
        .inner
        .dropped
        .get_or_init(CancellationToken::new)
        .clone(),
      partial: Arc::clone(&self.partial),
      started_at: self.started_at,
      started_at_monotonic: self.started_at_monotonic,
      marks: Arc::clone(&self.marks),
    }
  }

  pub fn push(&self, mut event: AssistantMessageEvent) {
    self.mark(&mut event);
    self.inner.push(event);
  }

  pub(crate) fn push_with_result(&self, mut event: AssistantMessageEvent) {
    self.mark(&mut event);
    self.inner.push_or(event, |rejected| {
      self.inner.end(rejected.terminal_message().cloned());
    });
  }

  fn mark(&self, event: &mut AssistantMessageEvent) {
    match event {
      AssistantMessageEvent::Done { message, .. }
      | AssistantMessageEvent::Error { error: message, .. } => self.time(message),
      AssistantMessageEvent::Start { .. } => {
        let at = self.started_at_monotonic.elapsed();
        let mut marks = self.marks.lock().unwrap_or_else(PoisonError::into_inner);
        marks.first_byte.get_or_insert(at);
      }
      AssistantMessageEvent::TextStart { .. }
      | AssistantMessageEvent::TextDelta { .. }
      | AssistantMessageEvent::ThinkingStart { .. }
      | AssistantMessageEvent::ThinkingDelta { .. }
      | AssistantMessageEvent::ToolCallStart { .. }
      | AssistantMessageEvent::ToolCallDelta { .. } => {
        let at = self.started_at_monotonic.elapsed();
        let mut marks = self.marks.lock().unwrap_or_else(PoisonError::into_inner);
        marks.first_token.get_or_insert(at);
        marks.last_token = Some(at);
      }
      AssistantMessageEvent::PromptProgress { .. }
      | AssistantMessageEvent::TextEnd { .. }
      | AssistantMessageEvent::ThinkingEnd { .. }
      | AssistantMessageEvent::ToolCallEnd { .. } => {}
    }
  }

  pub(crate) fn streaming_partial(&self, output: &AssistantMessage) -> StreamingPartial {
    let partial = self.partial.get_or_init(|| Partial::new(output.clone()));
    StreamingPartial::new(partial.clone())
  }

  pub(crate) fn push_streaming(
    &self,
    writer: &StreamingPartial,
    output: &AssistantMessage,
    event: impl FnOnce(Partial) -> AssistantMessageEvent,
  ) {
    let event = event(writer.partial());
    writer.publish(output, &event);
    self.push(event);
  }

  pub fn push_partial(
    &self,
    output: &AssistantMessage,
    event: impl FnOnce(Partial) -> AssistantMessageEvent,
  ) {
    let mut fresh = false;
    let partial = self.partial.get_or_init(|| {
      fresh = true;
      Partial::new(output.clone())
    });
    let event = event(partial.clone());
    if !fresh {
      partial.publish(output, &event);
    }
    self.push(event);
  }

  pub fn publish_partial(&self, output: &AssistantMessage) {
    if let Some(partial) = self.partial.get() {
      partial.replace(output);
    }
  }

  pub fn end(&self, mut result: Option<AssistantMessage>) {
    if let Some(message) = &mut result {
      self.time(message);
    }
    self.inner.end(result);
  }

  fn time(&self, message: &mut AssistantMessage) {
    if self.inner.inner.lock().done
      || message.duration_ms.is_some()
      || message.timestamp < self.started_at
    {
      return;
    }
    message.duration_ms = Some(whole_ms(self.started_at_monotonic.elapsed()));
    let marks = self.marks.lock().unwrap_or_else(PoisonError::into_inner);
    message.timing = Some(ResponseTiming {
      first_byte_ms: marks.first_byte.map(whole_ms),
      first_token_ms: marks.first_token.map(whole_ms),
      last_token_ms: marks.last_token.map(whole_ms),
    });
  }

  #[must_use]
  pub fn events(&self) -> EventStreamIter<AssistantMessageEvent, AssistantMessage> {
    self.inner.events()
  }

  pub async fn result(&self) -> AssistantMessage {
    self.inner.result().await
  }

  pub async fn into_result(self) -> AssistantMessage {
    self.inner.into_result().await
  }
}

fn whole_ms(elapsed: Duration) -> u64 {
  let rounded = (elapsed + Duration::from_micros(500)).as_millis();
  u64::try_from(rounded).unwrap_or(u64::MAX)
}

#[must_use]
pub fn create_assistant_message_event_stream() -> AssistantMessageEventStream {
  AssistantMessageEventStream::new()
}

#[cfg(test)]
#[path = "event_stream_tests.rs"]
mod tests;
