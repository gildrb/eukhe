use std::future::Future;

use eukhe_chord::context::{AbortController, AbortSignal};

use super::diagnostics::{ErrorObject, Thrown};

/// The signal's reason, or an `AbortError` when it has none.
fn abort_reason(signal: &AbortSignal) -> Thrown {
  signal
    .reason()
    .unwrap_or_else(|| ErrorObject::named("AbortError", "The operation was aborted").thrown())
}

/// Register before the race starts. Dropping a losing wait cancels only
/// its private token so the next registration can prune the follower.
pub(crate) fn registered_abort(signal: &AbortSignal) -> impl Future<Output = ()> + 'static {
  let guard = signal.cancellation_token().drop_guard();
  async move { guard.token().cancelled().await }
}

/// A future that resolves only when `signal` aborts; it never resolves
/// without one. The losing branch of a `select!` against a wait that must be
/// cancelled by an abort.
pub async fn abort_wait(signal: Option<&AbortSignal>) {
  if let Some(signal) = signal {
    registered_abort(signal).await;
  } else {
    let () = std::future::pending().await;
  }
}

/// Create an operation-local signal for public APIs whose signal is optional.
#[must_use]
pub fn operation_signal(signal: Option<AbortSignal>) -> AbortSignal {
  signal.unwrap_or_else(|| AbortController::new().signal())
}

/// Wait for the watch notification, which precedes token cancellation.
/// An absent signal never resolves.
pub(crate) async fn wait_for_abort_reason(signal: Option<&AbortSignal>) -> Thrown {
  if let Some(signal) = signal {
    signal.cancelled().await
  } else {
    std::future::pending().await
  }
}

/// Give cancellation priority when both futures are ready. Without a
/// signal, poll the operation directly.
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

/// Rejection by the signal takes precedence over a simultaneous deadline,
/// then the exchange. The caller owns when its timer starts.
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

/// Stop waiting for an operation when `signal` aborts, while the abandoned
/// operation keeps running to completion (it is spawned, as the TS promise
/// keeps running and is observed so a later failure is always handled).
///
/// # Errors
///
/// Returns the abort reason when `signal` aborts first, otherwise the
/// operation's error.
///
/// # Panics
///
/// Resumes the operation's panic.
pub async fn race_with_abort_signal<T: Send + 'static>(
  operation: impl Future<Output = Result<T, Thrown>> + Send + 'static,
  signal: &AbortSignal,
) -> Result<T, Thrown> {
  if signal.aborted() {
    // Detached: the operation finishes on its own and its outcome is dropped.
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
