use super::pulled;
use eukhe_chord::context::AbortController;
use eukhe_types::pi_ai::AssistantMessageEvent;
use std::time::Duration;

/// Regression: an interrupt must not wait for the provider to speak.
/// The request loop used to await the provider's next frame before it
/// looked at the run's abort, so Escape on a thinking model appeared
/// to do nothing for seconds.
#[tokio::test]
async fn an_abort_ends_a_silent_stream_at_once() {
  let controller = AbortController::new();
  let token = controller.signal().cancellation_token();
  // `pending` never yields: the pull can only end through the abort.
  let mut events = futures::stream::pending::<AssistantMessageEvent>();
  tokio::spawn(async move {
    tokio::time::sleep(Duration::from_millis(50)).await;
    controller.abort(None);
  });
  let pulled = tokio::time::timeout(Duration::from_secs(5), pulled(&mut events, Some(&token)))
    .await
    .expect("an abort must not wait for the provider's next frame");
  assert!(pulled.is_none(), "a silent stream must end on the abort");
}

/// An abort signal that never fires leaves the pull to the stream, and
/// a stream that ends is not an abort.
#[tokio::test]
async fn a_live_signal_still_reports_the_streams_end() {
  let controller = AbortController::new();
  let token = controller.signal().cancellation_token();
  let mut events = futures::stream::iter(Vec::<AssistantMessageEvent>::new());
  assert_eq!(pulled(&mut events, Some(&token)).await, Some(None));
}

/// A request without an abort signal pulls the stream directly.
#[tokio::test]
async fn a_request_without_a_signal_just_pulls() {
  let mut events = futures::stream::iter(Vec::<AssistantMessageEvent>::new());
  assert_eq!(pulled(&mut events, None).await, Some(None));
}
