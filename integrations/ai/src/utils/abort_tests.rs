use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::*;

#[tokio::test]
async fn returns_the_operation_result_while_the_signal_is_open() {
  let signal = operation_signal(None);
  assert!(!signal.aborted());
  let result = race_with_abort_signal(async { Ok::<_, Thrown>(7) }, &signal).await;
  assert_eq!(result.unwrap(), 7);
  let failed = race_with_abort_signal(
    async { Err::<i32, _>(ErrorObject::new("boom").thrown()) },
    &signal,
  )
  .await;
  assert_eq!(failed.unwrap_err().to_string(), "boom");
}

#[tokio::test]
async fn rejects_with_the_abort_reason_and_keeps_the_abandoned_operation_running() {
  let controller = AbortController::new();
  let signal = operation_signal(Some(controller.signal()));
  let (release, released) = tokio::sync::oneshot::channel::<()>();
  let finished = Arc::new(AtomicBool::new(false));
  let flag = Arc::clone(&finished);
  let operation = async move {
    released.await.ok();
    flag.store(true, Ordering::SeqCst);
    Ok::<_, Thrown>(())
  };
  let race = race_with_abort_signal(operation, &signal);
  let abort = async {
    tokio::task::yield_now().await;
    controller.abort(Some(ErrorObject::named("AbortError", "stop").thrown()));
  };
  let (result, ()) = tokio::join!(race, abort);
  assert_eq!(result.unwrap_err().to_string(), "stop");
  release.send(()).unwrap();
  while !finished.load(Ordering::SeqCst) {
    tokio::task::yield_now().await;
  }

  let already = race_with_abort_signal(async { Ok::<_, Thrown>(1) }, &signal).await;
  assert_eq!(already.unwrap_err().to_string(), "stop");
}
