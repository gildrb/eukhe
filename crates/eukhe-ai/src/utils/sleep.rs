use std::time::Duration;

use eukhe_chord::context::{AbortError, AbortSignal};

use super::abort::registered_abort;
use super::diagnostics::Thrown;

/// Largest `setTimeout` delay Node accepts (2^31 - 1 ms).
const TIMEOUT_MAX_MS: f64 = 2_147_483_647.0;

/// The delay Node's `setTimeout(fn, ms)` waits: values below 1, above
/// 2^31 - 1, or `NaN` become 1 ms; fractions are truncated.
#[must_use]
pub fn timer_duration(ms: f64) -> Duration {
  let ms = if (1.0..=TIMEOUT_MAX_MS).contains(&ms) {
    ms.trunc()
  } else {
    1.0
  };
  // In range: 1 ≤ ms ≤ 2^31 - 1, a whole number.
  #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
  Duration::from_millis(ms as u64)
}

/// Sleep `ms` milliseconds unless `signal` aborts first.
///
/// # Errors
///
/// Returns the signal's abort reason when it is already aborted or aborts
/// during the sleep.
pub async fn sleep(ms: f64, signal: &AbortSignal) -> Result<(), Thrown> {
  signal.throw_if_aborted()?;
  let aborted = registered_abort(signal);
  tokio::select! {
      biased;
      () = aborted => Err(signal.reason().unwrap_or_else(|| std::sync::Arc::new(AbortError))),
      () = tokio::time::sleep(timer_duration(ms)) => Ok(()),
  }
}

#[cfg(test)]
#[path = "sleep_tests.rs"]
mod tests;
