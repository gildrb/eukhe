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
fn returned_delta_precedes_the_rest_of_a_buffered_reply() {
  let stream = AssistantMessageEventStream::new();
  let mut first = stream.events();
  assert!(first.next().now_or_never().is_none());
  let partial = Partial::new(message(1, None));
  let reply = [
    AssistantMessageEvent::ThinkingDelta {
      content_index: 2,
      delta: "why".into(),
      partial: partial.clone(),
    },
    AssistantMessageEvent::TextDelta {
      content_index: 3,
      delta: "answer".into(),
      partial: partial.clone(),
    },
    AssistantMessageEvent::ToolCallDelta {
      content_index: 4,
      delta: "{\"q\":".into(),
      partial: partial.clone(),
    },
    done(message(2, None)),
  ];
  for event in &reply {
    stream.push(event.clone());
  }
  drop(first);
  partial.replace(&message(3, None));
  let received = stream.events().collect::<Vec<_>>().now_or_never();
  assert_eq!(received.as_deref(), Some(reply.as_slice()));
  assert_eq!(stream.result().now_or_never(), Some(message(2, None)));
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

#[test]
fn live_reads_and_a_reader_replacement_do_not_change_streamed_output() {
  use eukhe_types::pi_ai::{AssistantContentBlock, TextContent};

  let stream = AssistantMessageEventStream::new();
  let mut output = message(1, None);
  let writer = stream.streaming_partial(&output);
  let partial = writer.partial();
  assert!(partial.content_is_empty());
  output
    .content
    .push(AssistantContentBlock::Text(TextContent::new("")));
  let append = |delta: &str| {
    writer.publish(
      &output,
      &AssistantMessageEvent::TextDelta {
        content_index: 0,
        delta: delta.to_owned(),
        partial: partial.clone(),
      },
    );
  };
  append("one");
  let first = partial.snapshot();
  append(" two");
  let expected = vec![AssistantContentBlock::Text(TextContent::new("one two"))];
  assert_eq!(partial.snapshot().content, expected);
  assert_eq!(
    first.content,
    [AssistantContentBlock::Text(TextContent::new("one"))]
  );
  stream.publish_partial(&message(2, None));
  assert!(partial.content_is_empty());
  writer.flush(&mut output);
  assert_eq!(output.content, expected);
  assert_eq!(partial.snapshot(), message(2, None));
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
