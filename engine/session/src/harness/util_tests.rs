use eukhe_chord::context::{with_cancel, BACKGROUND_CONTEXT};

use super::*;

#[tokio::test]
async fn resolves_rejects_and_cancels_waiters() {
  let waiters: Waiters<u32, &'static str> = Waiters::new();
  let first = waiters.add(1, &BACKGROUND_CONTEXT);
  let (cx, cancel) = with_cancel(&BACKGROUND_CONTEXT);
  let cancelled = waiters.add(1, &cx);
  let other = waiters.add(2, &BACKGROUND_CONTEXT);
  assert_eq!(waiters.keys(), vec![1, 2]);
  cancel.cancel(None);
  assert!(matches!(cancelled.await, Err(SessionError::Aborted(_))));
  waiters.resolve(&1, &"done");
  assert_eq!(first.await.ok(), Some("done"));
  assert_eq!(waiters.keys(), vec![2]);
  waiters.reject_all(&harness_closed());
  assert_eq!(
    other.await.err().map(|error| error.to_string()),
    Some("Harness is closed".to_owned())
  );
  assert_eq!(waiters.keys().len(), 0);
}

#[test]
fn dropping_a_wait_future_removes_its_registration() {
  let waiters: Waiters<u32, &'static str> = Waiters::new();
  let pending = waiters.add(1, &BACKGROUND_CONTEXT);
  assert_eq!(waiters.keys(), vec![1]);
  drop(pending);
  assert_eq!(waiters.keys(), [] as [u32; 0]);
}
