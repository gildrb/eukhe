use super::*;
use crate::utils::diagnostics::ErrorObject;

#[tokio::test]
async fn combines_zero_one_and_many_signals() {
  assert!(combine_abort_signals(&[None, None]).signal.is_none());

  let only = AbortController::new();
  let single = combine_abort_signals(&[None, Some(only.signal())]);
  assert!(single
    .signal
    .as_ref()
    .is_some_and(|signal| signal.same(&only.signal())));

  let first = AbortController::new();
  let second = AbortController::new();
  let combined = combine_abort_signals(&[Some(first.signal()), Some(second.signal())]);
  let signal = combined.signal.clone().unwrap();
  assert!(!signal.aborted());
  second.abort(Some(ErrorObject::new("second").thrown()));
  signal.cancellation_token().cancelled().await;
  assert_eq!(signal.reason().unwrap().to_string(), "second");
}

#[tokio::test]
async fn uses_an_already_aborted_source_and_detaches_on_cleanup() {
  let aborted = AbortController::new();
  aborted.abort(Some(ErrorObject::new("early").thrown()));
  let other = AbortController::new();
  let combined = combine_abort_signals(&[Some(other.signal()), Some(aborted.signal())]);
  assert_eq!(
    combined.signal.unwrap().reason().unwrap().to_string(),
    "early"
  );

  let first = AbortController::new();
  let second = AbortController::new();
  let detached = combine_abort_signals(&[Some(first.signal()), Some(second.signal())]);
  detached.cleanup();
  tokio::task::yield_now().await;
  first.abort(None);
  tokio::task::yield_now().await;
  assert!(!detached.signal.unwrap().aborted());
}
