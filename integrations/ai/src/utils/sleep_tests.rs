use eukhe_chord::context::AbortController;

use super::*;
use crate::utils::diagnostics::ErrorObject;

#[test]
fn clamps_delays_like_node_set_timeout() {
  assert_eq!(timer_duration(0.0), Duration::from_millis(1));
  assert_eq!(timer_duration(f64::NAN), Duration::from_millis(1));
  assert_eq!(timer_duration(1.9), Duration::from_millis(1));
  assert_eq!(timer_duration(250.7), Duration::from_millis(250));
  assert_eq!(timer_duration(3e9), Duration::from_millis(1));
}

#[tokio::test(start_paused = true)]
async fn sleeps_until_the_delay_or_the_abort() {
  let controller = AbortController::new();
  let start = tokio::time::Instant::now();
  sleep(1000.0, &controller.signal()).await.unwrap();
  assert_eq!(start.elapsed(), Duration::from_secs(1));

  let signal = controller.signal();
  let sleeping = sleep(60_000.0, &signal);
  let abort = async {
    tokio::task::yield_now().await;
    controller.abort(Some(ErrorObject::new("cancelled").thrown()));
  };
  let (result, ()) = tokio::join!(sleeping, abort);
  assert_eq!(result.unwrap_err().to_string(), "cancelled");
  assert_eq!(
    sleep(1.0, &signal).await.unwrap_err().to_string(),
    "cancelled"
  );
}
