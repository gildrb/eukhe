use eukhe_chord::context::{AbortController, AbortSignal};
use futures::future::{select, select_all, Either};
use tokio_util::sync::CancellationToken;

use super::abort::registered_abort;

/// The abort listeners of a combined signal.
#[derive(Debug)]
struct Listeners {
  controller: AbortController,
  watched: Vec<AbortSignal>,
  stop: CancellationToken,
}

impl Listeners {
  /// Forward an abort that already happened at a source.
  fn forward_pending_abort(&self) {
    if self.controller.signal().aborted() {
      return;
    }
    if let Some(source) = self.watched.iter().find(|signal| signal.aborted()) {
      self.controller.abort(source.reason());
    }
  }
}

/// A combined signal and the cleanup that detaches it from its sources.
#[derive(Debug)]
pub struct CombinedAbortSignal {
  /// `None` when no source signal was given.
  pub signal: Option<AbortSignal>,
  listeners: Option<Listeners>,
}

impl CombinedAbortSignal {
  /// Stop following the source signals. A source abort that happened
  /// before this call still reaches the combined signal (TS listeners fire
  /// synchronously), later ones do not.
  pub fn cleanup(&self) {
    if let Some(listeners) = &self.listeners {
      listeners.forward_pending_abort();
      listeners.stop.cancel();
    }
  }
}

/// TS `combineAbortSignals(signals)`: no signal for no sources, the source
/// itself for one, otherwise a new signal that aborts with the reason of the
/// first source to abort (immediately when one already has).
///
/// # Panics
///
/// With two or more pending sources the listener runs as a Tokio task, so the
/// call must happen inside a Tokio runtime.
#[must_use]
pub fn combine_abort_signals(signals: &[Option<AbortSignal>]) -> CombinedAbortSignal {
  let active: Vec<&AbortSignal> = signals.iter().flatten().collect();
  if active.is_empty() {
    return CombinedAbortSignal {
      signal: None,
      listeners: None,
    };
  }
  if let [single] = active.as_slice() {
    return CombinedAbortSignal {
      signal: Some((*single).clone()),
      listeners: None,
    };
  }
  let controller = AbortController::new();
  let first_aborted = active.iter().position(|signal| signal.aborted());
  let (watched, aborted) = active.split_at(first_aborted.unwrap_or(active.len()));
  if let Some(source) = aborted.first() {
    controller.abort(source.reason());
  }
  let watched: Vec<AbortSignal> = watched.iter().map(|signal| (*signal).clone()).collect();
  let combined = controller.signal();
  let listeners = Listeners {
    controller,
    watched,
    stop: CancellationToken::new(),
  };
  if !combined.aborted() {
    let controller = listeners.controller.clone();
    let watched = listeners.watched.clone();
    let stop = listeners.stop.clone();
    tokio::spawn(async move {
      let aborts = select_all(
        watched
          .iter()
          .map(|signal| Box::pin(registered_abort(signal))),
      );
      let stopped = Box::pin(stop.clone().cancelled_owned());
      if let Either::Left((((), index, _), _)) = select(aborts, stopped).await {
        // An abort observed after `cleanup()` never propagates.
        if !stop.is_cancelled() {
          controller.abort(watched[index].reason());
        }
      }
    });
  }
  CombinedAbortSignal {
    signal: Some(combined),
    listeners: Some(listeners),
  }
}

#[cfg(test)]
#[path = "abort_signals_tests.rs"]
mod tests;
