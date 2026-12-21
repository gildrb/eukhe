//! Push-based async event streams.
//!
//! [`EventStream`] is a cloneable handle: producers `push` events and `end`
//! the stream, consumers iterate with [`EventStream::events`] (TS
//! `for await`) and await the final result with [`EventStream::result`].
//! As in TS, an event pushed while a consumer is waiting goes straight to the
//! longest-waiting consumer; otherwise it is queued.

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

use eukhe_types::pi_ai::{AssistantMessage, AssistantMessageEvent, Partial, ResponseTiming};

type Completion<T, R> = Box<dyn Fn(&T) -> Option<R> + Send + Sync>;

/// What a waiting consumer received.
enum Delivery<T> {
  /// Still waiting; holds the consumer's latest waker.
  Waiting(Waker),
  /// An event (`Some`) or the end of the stream (`None`).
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
    match previous {
      Delivery::Waiting(waker) => Some(waker),
      Delivery::Ready(_) => None,
    }
  }
}

struct State<T> {
  queue: VecDeque<T>,
  waiting: VecDeque<Arc<Waiter<T>>>,
  done: bool,
  /// Set by [`EventStream::into_result`]: events no consumer is waiting
  /// for are dropped instead of queued.
  discard: bool,
}

struct Inner<T, R> {
  state: Mutex<State<T>>,
  result: OnceLock<R>,
  resolved: Notify,
  completion: Completion<T, R>,
  /// Absent unless a weak producer observes consumer lifetime.
  dropped: OnceLock<CancellationToken>,
}

impl<T, R> Inner<T, R> {
  fn lock(&self) -> std::sync::MutexGuard<'_, State<T>> {
    self.state.lock().unwrap_or_else(PoisonError::into_inner)
  }

  fn finish(&self, mut state: std::sync::MutexGuard<'_, State<T>>, wake: Option<Waker>) {
    state.done = true;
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

/// Generic event stream for async iteration (TS `EventStream<T, R>`).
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
  /// A stream that completes at the first event for which `is_complete`
  /// holds, resolving the final result with `extract_result(event)`.
  pub fn new(
    is_complete: impl Fn(&T) -> bool + Send + Sync + 'static,
    extract_result: impl Fn(&T) -> R + Send + Sync + 'static,
  ) -> Self {
    Self::with_completion(move |event| is_complete(event).then(|| extract_result(event)))
  }

  fn with_completion(completion: impl Fn(&T) -> Option<R> + Send + Sync + 'static) -> Self {
    Self {
      inner: Arc::new(Inner {
        state: Mutex::new(State {
          queue: VecDeque::new(),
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

  /// Deliver an event. Ignored after the stream is done.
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
    // Selection and delivery are indivisible to a cancelling consumer.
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

  /// End the stream, resolving the final result with `result` when given
  /// (and not resolved yet). Waiting consumers see the end.
  pub fn end(&self, result: Option<R>) {
    let state = self.inner.lock();
    if let Some(result) = result {
      let _ = self.inner.result.set(result);
    }
    self.inner.finish(state, /*wake*/ None);
  }

  /// A consumer (TS `for await`) that yields queued and future events until
  /// the stream ends.
  #[must_use]
  pub fn events(&self) -> EventStreamIter<T, R> {
    EventStreamIter {
      stream: self.clone(),
      waiter: None,
    }
  }

  /// The final result. Pending forever when the stream ends without one.
  pub async fn result(&self) -> R {
    loop {
      // Register before reading: a resolution between the two cannot be lost.
      let notified = self.inner.resolved.notified();
      if let Some(result) = self.inner.result.get() {
        return result.clone();
      }
      notified.await;
    }
  }

  /// [`EventStream::result`] for a caller that reads no events: queued
  /// events are dropped and later ones are no longer queued (a consumer
  /// already waiting on another handle still receives them), so a
  /// result-only request holds the result, not every event.
  pub async fn into_result(self) -> R {
    {
      let mut state = self.inner.lock();
      state.discard = true;
      state.queue = VecDeque::new();
    }
    self.result().await
  }
}

/// One consumer of an [`EventStream`]; a [`Stream`] of its events.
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
  /// Forward an unconsumed event to the next waiter, or return it to the queue.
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

/// Event stream of one assistant response (TS `AssistantMessageEventStream`):
/// completes at `done` or `error` with the final assistant message.
///
/// It also times the response: the final message (`done` or `error` event, or
/// the result passed to `end()`) gets `duration_ms` and `timing` (the first
/// byte at `start`, the first and the last token at the text, thinking and
/// tool-call starts and deltas), measured with a monotonic clock from the
/// stream's creation, unless the message already has a duration or its
/// `timestamp` predates the stream. A stream that forwards a response which
/// started elsewhere, such as a deferred result fetched later, therefore
/// leaves it untimed.
#[derive(Clone, Debug)]
pub struct AssistantMessageEventStream {
  inner: EventStream<AssistantMessageEvent, AssistantMessage>,
  /// The live partial of [`Self::push_partial`], created at its first call.
  partial: Arc<OnceLock<Partial>>,
  started_at: u64,
  started_at_monotonic: Instant,
  marks: Arc<Mutex<StreamMarks>>,
}

/// A producer's non-owning handle. Only streams, event iterators and result
/// futures retain consumer ownership; this handle cannot keep a response alive.
#[derive(Clone, Debug)]
pub struct WeakAssistantMessageEventStream {
  inner: Weak<Inner<AssistantMessageEvent, AssistantMessage>>,
  dropped: CancellationToken,
  partial: Arc<OnceLock<Partial>>,
  started_at: u64,
  started_at_monotonic: Instant,
  marks: Arc<Mutex<StreamMarks>>,
}

/// Request-local cancellation that follows its caller and aborts upstream work
/// when its forwarding owner exits. It never aborts the caller or sibling work.
#[derive(Debug)]
pub struct StreamCancellation {
  controller: AbortController,
  signal: AbortSignal,
  // Combined signals follow sources weakly; retain the parent's entire chain.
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
    let signal = match &parent {
      Some(parent) => AbortSignal::any(&[parent.clone(), controller.signal()]),
      None => controller.signal(),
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
  /// Borrow the live stream for a synchronous publication. Do not retain the
  /// returned handle across a wait: it owns the same lifetime as a consumer.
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

  /// Resolves when the last stream handle, iterator or result owner is dropped.
  pub async fn closed(&self) {
    self.dropped.cancelled().await;
  }

  #[must_use]
  pub fn is_closed(&self) -> bool {
    self.inner.strong_count() == 0
  }

  /// Publish only while a consumer still owns this response.
  pub fn push(&self, event: AssistantMessageEvent) {
    if let Some(stream) = self.upgrade() {
      stream.push(event);
    }
  }

  /// End only while a consumer still owns this response.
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

/// When the stream reached each [`ResponseTiming`] mark, after its creation.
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
  /// An empty stream.
  #[must_use]
  pub fn new() -> Self {
    let started_at = crate::utils::now_ms();
    let started_at_monotonic = Instant::now();
    Self {
      inner: EventStream::with_completion(|event: &AssistantMessageEvent| {
        event.terminal_message().cloned()
      }),
      partial: Arc::new(OnceLock::new()),
      started_at,
      started_at_monotonic,
      marks: Arc::new(Mutex::new(StreamMarks::default())),
    }
  }

  /// A producer handle that does not retain consumers or their event queue.
  /// Cloned streams, iterators and result-only consumers keep it open together.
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

  /// See [`EventStream::push`]. Marks the first byte and the tokens, and
  /// times the final message of a `done` or `error` event.
  pub fn push(&self, mut event: AssistantMessageEvent) {
    self.mark(&mut event);
    self.inner.push(event);
  }

  /// A consumer can close the event queue without settling the result.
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

  /// Publish `output` as the stream's live partial, then push the event
  /// `event` builds around it. The partial is shared, so publication reuses
  /// its immutable text.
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
    // A partial made from `output` already equals it.
    if !fresh {
      partial.publish(output, &event);
    }
    self.push(event);
  }

  /// Publish `output` as the live partial without an event: a change the
  /// event protocol has no event for (TS mutates its live partial in
  /// place). Before the first event there is no partial to update.
  pub fn publish_partial(&self, output: &AssistantMessage) {
    if let Some(partial) = self.partial.get() {
      partial.replace(output);
    }
  }

  /// See [`EventStream::end`]. Times the given result.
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

  /// See [`EventStream::events`].
  #[must_use]
  pub fn events(&self) -> EventStreamIter<AssistantMessageEvent, AssistantMessage> {
    self.inner.events()
  }

  /// See [`EventStream::result`].
  pub async fn result(&self) -> AssistantMessage {
    self.inner.result().await
  }

  /// See [`EventStream::into_result`].
  pub async fn into_result(self) -> AssistantMessage {
    self.inner.into_result().await
  }
}

/// `elapsed` in whole milliseconds (TS `Math.round(performance.now() -
/// start)`).
fn whole_ms(elapsed: Duration) -> u64 {
  let rounded = (elapsed + Duration::from_micros(500)).as_millis();
  u64::try_from(rounded).unwrap_or(u64::MAX)
}

/// Factory for [`AssistantMessageEventStream`] (for use in extensions).
#[must_use]
pub fn create_assistant_message_event_stream() -> AssistantMessageEventStream {
  AssistantMessageEventStream::new()
}

#[cfg(test)]
mod tests {
  use futures::{FutureExt, StreamExt};

  use super::*;

  fn numbers(is_complete: impl Fn(&i32) -> bool + Send + Sync + 'static) -> EventStream<i32, i32> {
    EventStream::new(is_complete, |event| *event)
  }

  #[test]
  fn stream_cancellation_retains_a_derived_parent_until_it_aborts() {
    let parent = AbortController::new();
    let derived = AbortSignal::any(&[parent.signal()]);
    let cancellation = StreamCancellation::new(Some(derived));
    parent.abort(None);
    assert!(cancellation.signal().aborted());
  }

  #[test]
  fn stream_cancellation_stops_upstream_without_aborting_its_parent() {
    let parent = AbortController::new();
    let cancellation = StreamCancellation::new(Some(parent.signal()));
    let upstream = cancellation.signal().clone();
    drop(cancellation);
    assert!(upstream.aborted());
    assert!(!parent.signal().aborted());
  }

  #[test]
  fn weak_producers_do_not_close_while_a_handle_or_iterator_remains() {
    let stream = AssistantMessageEventStream::new();
    let producer = stream.downgrade();
    let other_producer = producer.clone();
    let handle = stream.clone();
    let events = handle.events();
    drop(stream);
    assert!(producer.closed().now_or_never().is_none());
    drop(handle);
    assert!(producer.closed().now_or_never().is_none());
    drop(events);
    assert!(producer.closed().now_or_never().is_some());
    assert!(other_producer.closed().now_or_never().is_some());
    assert!(producer.upgrade().is_none());
  }

  #[tokio::test]
  async fn weak_producers_keep_into_result_alive_until_its_terminal_result() {
    let stream = AssistantMessageEventStream::new();
    let producer = stream.downgrade();
    let mut result = Box::pin(stream.into_result());
    assert!(producer.closed().now_or_never().is_none());
    assert!((&mut result).now_or_never().is_none());
    producer.upgrade().unwrap().push(done(message(1, None)));
    assert_eq!(result.await, message(1, None));
    assert!(producer.closed().now_or_never().is_some());
  }

  #[test]
  fn dropping_a_result_future_closes_its_weak_producer() {
    let stream = AssistantMessageEventStream::new();
    let producer = stream.downgrade();
    let mut result = Box::pin(stream.into_result());
    assert!((&mut result).now_or_never().is_none());
    drop(result);
    assert!(producer.closed().now_or_never().is_some());
    assert!(producer.upgrade().is_none());
  }

  #[tokio::test]
  async fn drains_buffered_events_in_order_and_ignores_events_pushed_after_completion() {
    let stream = numbers(|event| *event == 3);
    stream.push(1);
    stream.push(2);
    stream.push(3);
    stream.push(4);
    assert_eq!(stream.result().await, 3);
    assert_eq!(stream.events().collect::<Vec<_>>().await, [1, 2, 3]);
  }

  #[tokio::test]
  async fn into_result_drops_events_no_consumer_reads() {
    let stream = numbers(|event| *event == 3);
    stream.push(1);
    let mut result = Box::pin(stream.clone().into_result());
    assert_eq!((&mut result).now_or_never(), None);
    stream.push(2);
    stream.push(3);
    assert_eq!(result.await, 3);
    assert_eq!(stream.events().collect::<Vec<_>>().await, Vec::<i32>::new());
  }

  #[tokio::test]
  async fn preserves_order_when_events_arrive_after_buffered_draining_starts() {
    let stream = numbers(|_| false);
    stream.push(1);
    stream.push(2);
    let mut iterator = stream.events();
    assert_eq!(iterator.next().await, Some(1));
    stream.push(3);
    assert_eq!(iterator.next().await, Some(2));
    assert_eq!(iterator.next().await, Some(3));
    stream.end(Some(3));
    assert_eq!(iterator.next().await, None);
  }

  #[tokio::test]
  async fn delivers_events_to_waiting_consumers_in_registration_order() {
    let stream = numbers(|_| false);
    let mut first = stream.events();
    let mut second = stream.events();
    // Polling once registers each consumer as a waiter, like calling `next()` in TS.
    assert_eq!(first.next().now_or_never(), None);
    assert_eq!(second.next().now_or_never(), None);
    stream.push(1);
    stream.push(2);
    assert_eq!(first.next().await, Some(1));
    assert_eq!(second.next().await, Some(2));
  }

  #[tokio::test]
  async fn drains_buffered_events_after_end_and_resolves_the_explicit_result() {
    let stream: EventStream<i32, String> =
      EventStream::new(|_| false, |event: &i32| event.to_string());
    stream.push(1);
    stream.push(2);
    stream.end(Some("complete".to_owned()));
    assert_eq!(stream.result().await, "complete");
    assert_eq!(stream.events().collect::<Vec<_>>().await, [1, 2]);
  }

  #[tokio::test]
  async fn wakes_all_waiting_consumers_when_ended_without_a_result() {
    let stream = numbers(|_| false);
    let mut first = stream.events();
    let mut second = stream.events();
    assert_eq!(first.next().now_or_never(), None);
    assert_eq!(second.next().now_or_never(), None);
    stream.end(None);
    assert_eq!(first.next().await, None);
    assert_eq!(second.next().await, None);
    assert_eq!(stream.result().now_or_never(), None);
  }

  #[tokio::test]
  async fn a_dropped_waiting_consumer_returns_its_event_to_the_queue() {
    let stream = numbers(|_| false);
    let mut first = stream.events();
    assert_eq!(first.next().now_or_never(), None);
    stream.push(1);
    drop(first);
    let mut second = stream.events();
    assert_eq!(second.next().await, Some(1));
  }

  #[test]
  fn cancelling_a_delivery_hands_it_to_the_next_waiter() {
    let stream = numbers(|_| false);
    let mut first = stream.events();
    let mut next = stream.events();
    assert_eq!(first.next().now_or_never(), None);
    assert_eq!(next.next().now_or_never(), None);
    stream.push(1);
    drop(first);
    assert_eq!(next.next().now_or_never(), Some(Some(1)));
  }

  #[test]
  fn terminal_push_resolves_the_result_and_releases_all_waiters() {
    let stream = numbers(|n| *n == 3);
    let mut first = stream.events();
    let mut next = stream.events();
    assert_eq!(first.next().now_or_never(), None);
    assert_eq!(next.next().now_or_never(), None);
    stream.push(3);
    assert_eq!(next.next().now_or_never(), Some(None));
    assert_eq!(first.next().now_or_never(), Some(Some(3)));
    stream.end(Some(4));
    assert_eq!(stream.result().now_or_never(), Some(3));
  }

  #[test]
  fn explicit_result_can_settle_an_already_closed_queue() {
    let stream = AssistantMessageEventStream::new();
    stream.end(None);
    stream.push(done(message(1, None)));
    assert_eq!(stream.result().now_or_never(), None);
    stream.push_with_result(done(message(2, None)));
    assert_eq!(stream.result().now_or_never(), Some(message(2, None)));
    assert_eq!(stream.events().next().now_or_never(), Some(None));
  }

  fn message(timestamp: u64, duration_ms: Option<u64>) -> AssistantMessage {
    let mut message: AssistantMessage = serde_json::from_value(serde_json::json!({
        "role": "assistant",
        "content": [],
        "api": "openai-responses",
        "provider": "openai",
        "model": "m",
        "usage": {
            "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 0,
            "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 },
        },
        "stopReason": "stop",
        "timestamp": timestamp,
    }))
    .unwrap();
    message.duration_ms = duration_ms;
    message
  }

  #[test]
  fn a_delta_that_is_not_an_append_replaces_the_text() {
    use eukhe_types::pi_ai::{AssistantContentBlock, TextContent};

    let mut output = message(1, None);
    output
      .content
      .push(AssistantContentBlock::Text(TextContent::new("hello")));
    let partial = Partial::new(output.clone());
    let event = AssistantMessageEvent::TextDelta {
      content_index: 0,
      delta: "!".into(),
      partial: partial.clone(),
    };
    for text in ["hello world", "HELLO world!", "short"] {
      output.content[0] = AssistantContentBlock::Text(TextContent::new(text));
      partial.publish(&output, &event);
      partial.read(|live| assert_eq!(live, &output));
    }
  }

  fn done(message: AssistantMessage) -> AssistantMessageEvent {
    AssistantMessageEvent::Done {
      reason: eukhe_types::pi_ai::DoneReason::Stop,
      message,
    }
  }

  #[tokio::test]
  async fn sets_duration_on_the_final_done_or_error_message_of_a_response_it_saw_start() {
    let stream = AssistantMessageEventStream::new();
    stream.push(done(message(crate::utils::now_ms(), None)));
    assert!(stream.result().await.duration_ms.is_some());

    let failed = AssistantMessageEventStream::new();
    let mut error = message(crate::utils::now_ms(), None);
    error.stop_reason = eukhe_types::pi_ai::StopReason::Error;
    failed.push(AssistantMessageEvent::Error {
      reason: eukhe_types::pi_ai::ErrorReason::Error,
      error,
    });
    assert!(failed.result().await.duration_ms.is_some());

    let ended = AssistantMessageEventStream::new();
    ended.end(Some(message(crate::utils::now_ms(), None)));
    assert!(ended.result().await.duration_ms.is_some());
  }

  #[tokio::test]
  async fn keeps_an_existing_duration() {
    let preset = AssistantMessageEventStream::new();
    preset.push(done(message(crate::utils::now_ms(), Some(1234))));
    assert_eq!(preset.result().await.duration_ms, Some(1234));
  }

  #[tokio::test]
  async fn leaves_a_message_untimed_when_it_started_before_the_stream() {
    let stream = AssistantMessageEventStream::new();
    stream.push(done(message(crate::utils::now_ms() - 60_000, None)));
    assert_eq!(stream.result().await.duration_ms, None);
  }

  #[tokio::test]
  async fn does_not_time_a_message_pushed_after_the_stream_completed() {
    let stream = AssistantMessageEventStream::new();
    stream.push(done(message(crate::utils::now_ms(), None)));
    let mut late = message(crate::utils::now_ms(), None);
    stream.time(&mut late);
    assert_eq!(late.duration_ms, None);
  }

  #[tokio::test]
  async fn stamps_ordered_timing_from_the_start_and_the_token_events() {
    let stream = AssistantMessageEventStream::new();
    let output = message(crate::utils::now_ms(), None);
    stream.push_partial(&output, |partial| AssistantMessageEvent::Start { partial });
    stream.push_partial(&output, |partial| AssistantMessageEvent::TextStart {
      content_index: 0,
      partial,
    });
    for delta in ["a", "b", "c"] {
      stream.push_partial(&output, |partial| AssistantMessageEvent::TextDelta {
        content_index: 0,
        delta: delta.to_owned(),
        partial,
      });
    }
    stream.push(done(output));
    let result = stream.result().await;
    let Some(ResponseTiming {
      first_byte_ms: Some(first_byte),
      first_token_ms: Some(first_token),
      last_token_ms: Some(last_token),
    }) = result.timing
    else {
      panic!("every mark is set: {:?}", result.timing);
    };
    let duration = result.duration_ms.expect("duration is set");
    assert!(first_byte <= first_token, "{first_byte} <= {first_token}");
    assert!(first_token <= last_token, "{first_token} <= {last_token}");
    assert!(last_token <= duration, "{last_token} <= {duration}");
  }

  #[tokio::test]
  async fn a_response_without_tokens_has_only_the_first_byte() {
    let stream = AssistantMessageEventStream::new();
    let output = message(crate::utils::now_ms(), None);
    stream.push_partial(&output, |partial| AssistantMessageEvent::Start { partial });
    stream.push(done(output));
    let timing = stream.result().await.timing;
    assert!(
      matches!(
        timing,
        Some(ResponseTiming {
          first_byte_ms: Some(_),
          first_token_ms: None,
          last_token_ms: None,
        })
      ),
      "{timing:?}"
    );
  }

  #[tokio::test]
  async fn a_response_without_events_has_no_marks() {
    let stream = AssistantMessageEventStream::new();
    stream.end(Some(message(crate::utils::now_ms(), None)));
    assert_eq!(
      stream.result().await.timing,
      Some(ResponseTiming {
        first_byte_ms: None,
        first_token_ms: None,
        last_token_ms: None,
      })
    );
  }
}
