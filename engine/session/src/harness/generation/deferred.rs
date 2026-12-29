use super::entry::{self, Ask};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FailedPoll {
  Repoll,
  Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PollFailure {
  pub(crate) retryable: bool,
  pub(crate) failures: u32,
}

impl PollFailure {
  pub(crate) fn next(self, max_retries: u32) -> FailedPoll {
    let repoll = entry::ask(
      Ask::Poll,
      |w| {
        w.bool(self.retryable)
          .nat(u64::from(self.failures))
          .nat(u64::from(max_retries));
      },
      entry::bool,
    );
    if repoll {
      FailedPoll::Repoll
    } else {
      FailedPoll::Cancel
    }
  }
}

pub(crate) fn idle_after_stall(idle_ms: u64) -> u64 {
  eukhe_bend::expect_core(
    eukhe_bend::Entry::Retry,
    eukhe_bend::rules::retry::idle_after_stall(idle_ms),
  )
}
