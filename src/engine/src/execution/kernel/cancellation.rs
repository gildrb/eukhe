use std::sync::Arc;

use futures::stream::{FuturesUnordered, StreamExt};
use tokio_util::sync::CancellationToken;

#[derive(Debug)]
struct Listener(tokio::task::JoinHandle<()>);

impl Drop for Listener {
  fn drop(&mut self) {
    self.0.abort();
  }
}

#[derive(Debug, Clone, Default)]
pub struct AbortSignal {
  token: CancellationToken,
  _listener: Option<Arc<Listener>>,
}

impl AbortSignal {
  #[must_use]
  pub fn new() -> Self {
    Self::default()
  }

  #[must_use]
  pub fn from_token(token: tokio_util::sync::CancellationToken) -> Self {
    Self {
      token,
      _listener: None,
    }
  }

  #[must_use]
  pub fn aborted() -> Self {
    let signal = Self::new();
    signal.token.cancel();
    signal
  }

  pub fn abort(&self) {
    self.token.cancel();
  }

  #[must_use]
  pub fn is_aborted(&self) -> bool {
    self.token.is_cancelled()
  }

  pub async fn cancelled(&self) {
    self.token.cancelled().await;
  }

  #[must_use]
  pub fn token(&self) -> &CancellationToken {
    &self.token
  }

  #[must_use]
  pub fn is_active(signal: Option<&AbortSignal>) -> bool {
    if let Some(s) = signal {
      !s.is_aborted()
    } else {
      true
    }
  }

  #[must_use]
  pub fn any(sources: Vec<Option<AbortSignal>>) -> Option<AbortSignal> {
    let live: Vec<_> = sources.into_iter().flatten().collect();
    if live.is_empty() {
      return None;
    }
    let token = CancellationToken::new();
    let target = token.clone();
    let listener = tokio::spawn(async move {
      let mut waits: FuturesUnordered<_> = live.iter().map(AbortSignal::cancelled).collect();
      tokio::select! {
        () = target.cancelled() => {},
        _ = waits.next() => target.cancel(),
      }
    });
    Some(Self {
      token,
      _listener: Some(Arc::new(Listener(listener))),
    })
  }
}

pub(crate) fn merge_signals(
  caller: Option<&AbortSignal>,
  timeout: Option<AbortSignal>,
) -> Option<AbortSignal> {
  match (caller, timeout) {
    (None, None) => None,
    (Some(c), None) => Some(c.clone()),
    (None, Some(t)) => Some(t),
    (Some(c), Some(t)) => {
      if c.is_aborted() {
        return Some(c.clone());
      }
      if t.is_aborted() {
        return Some(t);
      }
      AbortSignal::any(vec![Some(c.clone()), Some(t)])
    }
  }
}

#[cfg(test)]
#[tokio::test]
async fn nested_merges_release_all_listeners_without_cancelling_sources() {
  let runtime = tokio::runtime::Handle::current().metrics();
  let before = runtime.num_alive_tasks();
  let source = AbortSignal::new();
  let nested = AbortSignal::any(vec![Some(source.clone())]);
  let merged = AbortSignal::any(vec![nested, Some(AbortSignal::new())]).expect("merged");
  tokio::task::yield_now().await;
  drop(merged);
  tokio::task::yield_now().await;
  assert_eq!(runtime.num_alive_tasks(), before);
  assert!(!source.is_aborted());
}

#[cfg(test)]
#[path = "cancellation_tests.rs"]
mod tests;
