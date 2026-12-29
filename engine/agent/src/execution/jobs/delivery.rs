use std::sync::PoisonError;

use eukhe_bend::rules::wait_any::{self, Delivery, Event, Phase, Target, Wake};
use eukhe_types::job::{CellStatus, JobSettled};

use super::{Job, JobKind};
use crate::lifecycle::JobSettledSink;

pub struct NoticeAdmission(Job);

impl NoticeAdmission {
  fn start(job: &Job) -> Self {
    job.inner.inputs.begin_notice(job.id());
    Self(job.clone())
  }
}

impl Drop for NoticeAdmission {
  fn drop(&mut self) {
    self.0.inner.inputs.finish_notice(self.0.id());
    self.0.pulse();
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
  if sink.is_some() {
    Wake::Notice
  } else {
    Wake::None
  }
}

impl Job {
  fn deliver(
    &self,
    event: Event,
    sink: Option<&JobSettledSink>,
    result: Option<JobResult>,
  ) -> Option<JobResult> {
    let mut notice = None;
    let delivered = {
      let mut slot = self
        .inner
        .slot
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
      if let Some(result) = result {
        slot.result.get_or_insert(result);
      }
      let stepped = wait_any::step(wake(sink), slot.delivery, event);
      slot.delivery = stepped.delivery;
      let delivered = stepped.delivered.then(|| slot.result.clone()).flatten();
      if let Some(sink) = sink {
        notice = delivered
          .and_then(|result| self.row(result))
          .map(|row| (sink, row, NoticeAdmission::start(self)));
        None
      } else {
        delivered
      }
    };
    self.pulse();
    if let Some((sink, row, admission)) = notice {
      sink(row, admission);
    }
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

  pub fn settle(&self, result: JobResult, sink: Option<&JobSettledSink>) {
    let _ = self.deliver(Event::Settles, sink, Some(result));
  }

  pub fn watch(&self) {
    let _never_delivers = self.deliver(Event::Watch, None, None);
  }

  pub fn unwatch(&self, sink: Option<&JobSettledSink>) {
    let _ = self.deliver(Event::Unwatch, sink, None);
  }

  #[must_use]
  pub fn take(&self) -> Option<JobResult> {
    let delivered = self.deliver(Event::Taken, None, None);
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
