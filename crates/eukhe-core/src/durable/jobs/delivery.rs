use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, PoisonError};

use eukhe_bend::rules::wait_any::{self, Delivery, Event, Phase, Target, Wake};
use eukhe_types::job::{CellStatus, JobSettled};

use super::{Job, JobKind};
use crate::durable::JobSettledSink;

pub struct NoticeAdmission {
  admitting: Arc<AtomicUsize>,
  pulse: Arc<tokio::sync::watch::Sender<u64>>,
}

impl NoticeAdmission {
  fn start(job: &Job) -> Self {
    job.inner.admitting.fetch_add(1, Ordering::SeqCst);
    Self {
      admitting: Arc::clone(&job.inner.admitting),
      pulse: Arc::clone(&job.inner.pulse),
    }
  }
}

impl Drop for NoticeAdmission {
  fn drop(&mut self) {
    self.admitting.fetch_sub(1, Ordering::SeqCst);
    self.pulse.send_modify(|beat| *beat = beat.wrapping_add(1));
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobResult {
  pub status: CellStatus,
  pub output: String,
}

pub(super) struct Slot {
  delivery: Delivery,
  result: Option<JobResult>,
}

impl Default for Slot {
  fn default() -> Self {
    Self {
      delivery: Delivery::FRESH,
      result: None,
    }
  }
}

fn wake(sink: Option<&JobSettledSink>) -> Wake {
  match sink {
    Some(_) => Wake::Notice,
    None => Wake::None,
  }
}

impl Job {
  fn deliver(&self, event: Event, wake: Wake, result: Option<JobResult>) -> Option<JobResult> {
    let delivered = {
      let mut slot = self
        .inner
        .slot
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
      if let Some(result) = result {
        slot.result.get_or_insert(result);
      }
      let stepped = wait_any::step(wake, slot.delivery, event);
      slot.delivery = stepped.delivery;
      stepped.delivered.then(|| slot.result.clone()).flatten()
    };
    self.pulse();
    delivered
  }

  fn row(&self, result: JobResult) -> Option<JobSettled> {
    let JobResult { status, output } = result;
    match self.kind() {
      JobKind::Cell => Some(JobSettled::Cell {
        job: self.id().clone(),
        status,
        output,
      }),
      JobKind::Shell => Some(JobSettled::Shell {
        job: self.id().clone(),
        status,
        output,
      }),
      JobKind::UserBash => None,
    }
  }

  fn notify(&self, delivered: Option<JobResult>, sink: Option<&JobSettledSink>) {
    if let (Some(result), Some(sink)) = (delivered, sink) {
      if let Some(row) = self.row(result) {
        sink(row, NoticeAdmission::start(self));
      }
    }
  }

  pub fn settle(&self, result: JobResult, sink: Option<&JobSettledSink>) {
    let delivered = self.deliver(Event::Settles, wake(sink), Some(result));
    self.notify(delivered, sink);
  }

  pub fn watch(&self) {
    let _never_delivers = self.deliver(Event::Watch, Wake::None, None);
  }

  pub fn unwatch(&self, sink: Option<&JobSettledSink>) {
    let delivered = self.deliver(Event::Unwatch, wake(sink), None);
    self.notify(delivered, sink);
  }

  #[must_use]
  pub fn take(&self) -> Option<JobResult> {
    let delivered = self.deliver(Event::Taken, Wake::None, None);
    delivered.or_else(|| self.result())
  }

  #[must_use]
  pub fn result(&self) -> Option<JobResult> {
    self
      .inner
      .slot
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .result
      .clone()
  }

  #[must_use]
  pub fn target(&self) -> Target {
    match self
      .inner
      .slot
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .delivery
      .phase
    {
      Phase::Live => Target::Running,
      Phase::Kept => Target::Ready,
      Phase::Sent => Target::Gone,
    }
  }
}
