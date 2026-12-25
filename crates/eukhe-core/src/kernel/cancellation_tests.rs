use super::*;

#[tokio::test]
async fn aborted_signal_short_circuits() {
  let signal = AbortSignal::aborted();
  assert!(signal.is_aborted());
  signal.cancelled().await;
}

#[tokio::test]
async fn any_merges_sources() {
  let a = AbortSignal::new();
  let merged = AbortSignal::any(vec![Some(a.clone()), Some(AbortSignal::new())]).unwrap();
  assert!(!merged.is_aborted());
  a.abort();
  // merged fires via the spawned listener
  tokio::time::timeout(std::time::Duration::from_secs(1), merged.cancelled())
    .await
    .expect("merged signal should fire");
}
