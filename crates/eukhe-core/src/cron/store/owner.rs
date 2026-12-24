use std::collections::HashSet;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use eukhe_bend::rules::cron::Who;
use eukhe_types::platform::process::ProcessIdentity;

use super::AgentCronDispatch;

pub(crate) enum Liveness {
  Platform,
  #[cfg(test)]
  Simulated(Arc<Mutex<HashSet<u32>>>),
}

impl Liveness {
  fn is_alive(&self, owner: &ProcessIdentity) -> bool {
    match self {
      Self::Platform => owner.is_alive(),
      #[cfg(test)]
      Self::Simulated(dead) => !dead
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(&owner.pid),
    }
  }
}

pub(crate) struct ClaimOwner {
  identity: ProcessIdentity,
  running: Mutex<HashSet<String>>,
  liveness: Liveness,
}

static THIS_PROCESS: LazyLock<Arc<ClaimOwner>> = LazyLock::new(|| {
  Arc::new(ClaimOwner::new(
    ProcessIdentity::current(),
    Liveness::Platform,
  ))
});

impl ClaimOwner {
  #[must_use]
  pub(crate) fn new(identity: ProcessIdentity, liveness: Liveness) -> Self {
    Self {
      identity,
      running: Mutex::new(HashSet::new()),
      liveness,
    }
  }

  pub(crate) fn this_process() -> Arc<Self> {
    Arc::clone(&THIS_PROCESS)
  }

  pub(crate) fn identity(&self) -> &ProcessIdentity {
    &self.identity
  }

  pub(crate) fn start_running(&self, dispatch_id: &str) {
    self
      .running
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(dispatch_id.to_string());
  }

  pub(crate) fn stop_running(&self, dispatch_id: &str) {
    self
      .running
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .remove(dispatch_id);
  }

  pub(crate) fn who(&self, owner: &ProcessIdentity, dispatch_id: &str) -> Who {
    if *owner == self.identity {
      return Who::Mine {
        running: self
          .running
          .lock()
          .unwrap_or_else(PoisonError::into_inner)
          .contains(dispatch_id),
      };
    }
    Who::Theirs {
      dead: !self.liveness.is_alive(owner),
    }
  }
}

pub struct RunningDispatch {
  dispatch: AgentCronDispatch,
  owner: Arc<ClaimOwner>,
}

impl RunningDispatch {
  pub(crate) fn new(dispatch: AgentCronDispatch, owner: Arc<ClaimOwner>) -> Self {
    Self { dispatch, owner }
  }

  #[must_use]
  pub fn dispatch(&self) -> &AgentCronDispatch {
    &self.dispatch
  }
}

impl Drop for RunningDispatch {
  fn drop(&mut self) {
    self.owner.stop_running(&self.dispatch.id);
  }
}

#[cfg(test)]
impl ClaimOwner {
  pub(crate) fn simulated(pid: u32, dead: &Arc<Mutex<HashSet<u32>>>) -> Arc<Self> {
    Arc::new(Self::new(
      ProcessIdentity {
        pid,
        process_start_id: Some(format!("sim:{pid}")),
      },
      Liveness::Simulated(Arc::clone(dead)),
    ))
  }
}
