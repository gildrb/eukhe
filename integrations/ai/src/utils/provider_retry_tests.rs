use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use eukhe_chord::context::AbortController;
use reqwest::header::{HeaderName, HeaderValue};
use serde_json::json;

use super::*;
use crate::utils::diagnostics::error_name;

fn provider_error(status: Option<u16>, headers: &[(&str, &str)]) -> Thrown {
  let mut map = HeaderMap::new();
  for (name, value) in headers {
    map.insert(
      HeaderName::from_bytes(name.as_bytes()).unwrap(),
      HeaderValue::from_str(value).unwrap(),
    );
  }
  ErrorObject {
    status: Some(status.map(|status| json!(status))),
    headers: Some(Some(map)),
    ..ErrorObject::new(format!(
      "Provider error: {}",
      status.map_or_else(|| "undefined".to_owned(), |status| status.to_string())
    ))
  }
  .thrown()
}

/// A request that fails with `errors` in order, then succeeds with "ok".
fn request(
  errors: Vec<Thrown>,
  calls: Arc<AtomicU32>,
) -> impl FnMut() -> std::future::Ready<Result<&'static str, Thrown>> {
  move || {
    let index = calls.fetch_add(1, Ordering::SeqCst) as usize;
    std::future::ready(errors.get(index).cloned().map_or(Ok("ok"), Err))
  }
}

#[tokio::test(start_paused = true)]
async fn retries_retryable_provider_errors() {
  let calls = Arc::new(AtomicU32::new(0));
  let options = ProviderRetryOptions {
    max_retries: Some(1),
    ..ProviderRetryOptions::default()
  };
  let start = tokio::time::Instant::now();
  let result = retry_provider_request(
    request(
      vec![provider_error(Some(429), &[("retry-after-ms", "1000")])],
      calls.clone(),
    ),
    &options,
  )
  .await;
  assert_eq!(result.unwrap(), "ok");
  assert_eq!(calls.load(Ordering::SeqCst), 2);
  assert_eq!(start.elapsed(), std::time::Duration::from_millis(1000));
}

#[tokio::test]
async fn does_not_retry_errors_the_provider_marks_as_non_retryable() {
  let error = provider_error(Some(429), &[("x-should-retry", "false")]);
  let calls = Arc::new(AtomicU32::new(0));
  let options = ProviderRetryOptions {
    max_retries: Some(2),
    ..ProviderRetryOptions::default()
  };
  let result = retry_provider_request(
    request(
      vec![error.clone(), error.clone(), error.clone()],
      calls.clone(),
    ),
    &options,
  )
  .await;
  assert!(Arc::ptr_eq(&result.unwrap_err(), &error));
  assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn does_not_retry_statuses_listed_in_no_retry_statuses() {
  let error = provider_error(Some(504), &[("retry-after-ms", "0")]);
  let calls = Arc::new(AtomicU32::new(0));
  let options = ProviderRetryOptions {
    max_retries: Some(2),
    no_retry_statuses: vec![504],
    ..ProviderRetryOptions::default()
  };
  let result = retry_provider_request(
    request(
      vec![error.clone(), error.clone(), error.clone()],
      calls.clone(),
    ),
    &options,
  )
  .await;
  assert!(Arc::ptr_eq(&result.unwrap_err(), &error));
  assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn rejects_a_provider_requested_retry_delay_above_the_limit() {
  let error = provider_error(Some(429), &[("retry-after", "277403")]);
  let calls = Arc::new(AtomicU32::new(0));
  let options = ProviderRetryOptions {
    max_retries: Some(1),
    max_retry_delay_ms: Some(1000.0),
    ..ProviderRetryOptions::default()
  };
  let result =
    retry_provider_request(request(vec![error.clone(), error], calls.clone()), &options).await;
  assert!(result
    .unwrap_err()
    .to_string()
    .contains("Server requested 277403s retry delay (max: 1s)"));
  assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn allows_disabling_the_provider_requested_retry_delay_cap() {
  let calls = Arc::new(AtomicU32::new(0));
  let options = ProviderRetryOptions {
    max_retries: Some(1),
    max_retry_delay_ms: Some(0.0),
    ..ProviderRetryOptions::default()
  };
  let start = tokio::time::Instant::now();
  let result = retry_provider_request(
    request(
      vec![provider_error(Some(429), &[("retry-after", "2")])],
      calls.clone(),
    ),
    &options,
  )
  .await;
  assert_eq!(result.unwrap(), "ok");
  assert_eq!(calls.load(Ordering::SeqCst), 2);
  assert_eq!(start.elapsed(), std::time::Duration::from_millis(2000));
}

#[tokio::test]
async fn aborts_a_provider_requested_retry_delay() {
  let controller = AbortController::new();
  let error = provider_error(Some(429), &[("retry-after", "277403")]);
  let calls = Arc::new(AtomicU32::new(0));
  let options = ProviderRetryOptions {
    max_retries: Some(2),
    max_retry_delay_ms: Some(0.0),
    signal: Some(controller.signal()),
    no_retry_statuses: Vec::new(),
  };
  let run = retry_provider_request(
    request(vec![error.clone(), error.clone(), error], calls.clone()),
    &options,
  );
  let abort = async {
    while calls.load(Ordering::SeqCst) == 0 {
      tokio::task::yield_now().await;
    }
    controller.abort(None);
  };
  let (result, ()) = tokio::join!(run, abort);
  assert_eq!(error_name(result.unwrap_err().as_ref()), "AbortError");
  assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn parses_http_dates() {
  let imf = parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT").unwrap();
  assert!((imf - 784_111_777_000.0).abs() < f64::EPSILON);
  let rfc850 = parse_http_date("Sunday, 06-Nov-94 08:49:37 GMT").unwrap();
  assert!((rfc850 - imf).abs() < f64::EPSILON);
  let asctime = parse_http_date("Sun Nov  6 08:49:37 1994").unwrap();
  assert!((asctime - imf).abs() < f64::EPSILON);
  assert_eq!(parse_http_date("soon"), None);
  assert_eq!(
    parse_http_date("Sun, 06 Jan -9223372036854775808 00:00:00 GMT"),
    None
  );
  assert_eq!(
    parse_http_date("Sunday, 06-Nov-9223372036854775807 00:00:00 GMT"),
    None
  );
}
