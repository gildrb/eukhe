use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Default)]
pub struct AbortSignal {
  token: CancellationToken,
}

impl AbortSignal {
  #[must_use]
  pub fn new() -> Self {
    Self::default()
  }

  #[must_use]
  pub fn from_token(token: tokio_util::sync::CancellationToken) -> Self {
    Self { token }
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
    let live: Vec<CancellationToken> = sources.into_iter().flatten().map(|s| s.token).collect();
    if live.is_empty() {
      return None;
    }
    let merged = AbortSignal::new();
    for token in live {
      let merged_clone = merged.clone();
      tokio::spawn(async move {
        token.cancelled().await;
        merged_clone.abort();
      });
    }
    Some(merged)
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
#[path = "cancellation_tests.rs"]
mod tests;
