//! Abort helpers for public APIs whose signal is optional.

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
    match signal {
        Some(signal) => registered_abort(signal).await,
        None => std::future::pending().await,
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
    match signal {
        Some(signal) => signal.cancelled().await,
        None => std::future::pending().await,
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
        joined = &mut handle => match joined {
            Ok(result) => result,
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            Err(error) => Err(super::diagnostics::thrown(error)),
        },
    }
}

#[cfg(test)]
mod tests {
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
}
