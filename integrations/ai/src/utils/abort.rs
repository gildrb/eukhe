use std::future::Future;

use eukhe_chord::context::{AbortController, AbortSignal};

use super::diagnostics::{ErrorObject, Thrown};

fn abort_reason(signal: &AbortSignal) -> Thrown {
  signal
    .reason()
    .unwrap_or_else(|| ErrorObject::named("AbortError", "The operation was aborted").thrown())
}

pub(crate) fn registered_abort(signal: &AbortSignal) -> impl Future<Output = ()> + 'static {
  let guard = signal.cancellation_token().drop_guard();
  async move { guard.token().cancelled().await }
}

pub async fn abort_wait(signal: Option<&AbortSignal>) {
  if let Some(signal) = signal {
    registered_abort(signal).await;
  } else {
    let () = std::future::pending().await;
  }
}

#[must_use]
pub fn operation_signal(signal: Option<AbortSignal>) -> AbortSignal {
  signal.unwrap_or_else(|| AbortController::new().signal())
}

pub(crate) async fn wait_for_abort_reason(signal: Option<&AbortSignal>) -> Thrown {
  if let Some(signal) = signal {
    signal.cancelled().await
  } else {
    std::future::pending().await
  }
}

pub(crate) async fn with_abort_priority<F: Future>(
  future: F,
  signal: Option<&AbortSignal>,
) -> Result<F::Output, Thrown> {
  let Some(signal) = signal else {
    return Ok(future.await);
  };
  tokio::select! {
      biased;
      reason = signal.cancelled() => Err(reason),
      output = future => Ok(output),
  }
}

pub(crate) async fn exchange_until<T, D: Future>(
  exchange: impl Future<Output = Result<T, Thrown>>,
  signal: Option<&AbortSignal>,
  deadline: D,
  timeout: impl FnOnce(D::Output) -> Thrown,
) -> Result<T, Thrown> {
  tokio::select! {
      biased;
      reason = wait_for_abort_reason(signal) => Err(reason),
      elapsed = deadline => Err(timeout(elapsed)),
      result = exchange => result,
  }
}

/// # Errors
/// # Panics
pub async fn race_with_abort_signal<T: Send + 'static>(
  operation: impl Future<Output = Result<T, Thrown>> + Send + 'static,
  signal: &AbortSignal,
) -> Result<T, Thrown> {
  if signal.aborted() {
    drop(tokio::spawn(operation));
    return Err(abort_reason(signal));
  }
  let mut handle = tokio::spawn(operation);
  let aborted = registered_abort(signal);
  tokio::select! {
      biased;
      () = aborted => Err(abort_reason(signal)),
      joined = &mut handle => joined.unwrap_or_else(|error| {
          if error.is_panic() {
            std::panic::resume_unwind(error.into_panic())
          }
          Err(super::diagnostics::thrown(error))
      }),
  }
}

#[cfg(test)]
#[path = "abort_tests.rs"]
mod tests;
