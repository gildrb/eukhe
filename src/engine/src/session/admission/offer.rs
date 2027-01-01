use std::sync::Arc;
use std::time::Duration;

use futures::future::poll_fn;
use tokio::sync::{watch, Mutex, MutexGuard};
use tokio::time::{sleep_until, Instant};

use super::{
  live, Admission, AdmissionController, AdmissionFeedback, AdmissionOutcome, AdmissionPriority,
  Collection, ControllerState, ProviderPermit, QueuedNotice,
};

#[derive(Debug)]
pub(super) enum Pacing {
  Open,
  Backoff {
    interval: Duration,
    next: Instant,
    expires: Instant,
  },
}

impl Pacing {
  const INITIAL: Duration = Duration::from_secs(1);
  const MAX: Duration = Duration::from_secs(8);
  const WINDOW: Duration = Duration::from_secs(30);

  pub(super) fn expire(&mut self) {
    if matches!(self, Self::Backoff { expires, .. } if Instant::now() >= *expires) {
      *self = Self::Open;
    }
  }

  pub(super) fn feedback(&mut self, feedback: AdmissionFeedback) {
    match feedback.outcome {
      AdmissionOutcome::Success => *self = Self::Open,
      AdmissionOutcome::RateLimited => {
        let now = Instant::now();
        let active = match self {
          Self::Backoff {
            interval, expires, ..
          } if now < *expires => Some(*interval),
          _ => None,
        };
        let requested = feedback
          .retry_after_ms
          .filter(|&ms| ms > 0)
          .map_or_else(
            || match active {
              Some(interval) => interval.saturating_mul(2),
              None => Self::INITIAL,
            },
            Duration::from_millis,
          )
          .min(Self::MAX);
        let interval = active.map_or(requested, |interval| interval.max(requested));
        *self = Self::Backoff {
          interval,
          next: now + interval,
          expires: now + Self::WINDOW,
        };
      }
      AdmissionOutcome::Rejected | AdmissionOutcome::Cancelled => {}
    }
  }

  pub(super) fn started(&mut self) {
    if let Self::Backoff {
      interval,
      next,
      expires,
    } = self
    {
      *next = (Instant::now() + *interval).min(*expires);
    }
  }
}

enum Wait {
  Capacity,
  Until(Instant),
}

impl Wait {
  async fn resume(self, capacity: &mut watch::Receiver<()>) {
    match self {
      Self::Capacity => {
        let _ = capacity.changed().await;
      }
      Self::Until(deadline) => tokio::select! {
        () = sleep_until(deadline) => {}
        _ = capacity.changed() => {}
      },
    }
  }
}

impl ControllerState {
  pub(super) fn pacing_deadline(
    &self,
    priority: AdmissionPriority,
    ticket: u64,
  ) -> Option<Instant> {
    let Pacing::Backoff { next, expires, .. } = self.pacing else {
      return None;
    };
    if self
      .live
      .tickets
      .iter()
      .take_while(|t| t.number < ticket)
      .any(|t| t.class == priority && t.status == live::Status::Granted)
    {
      return Some(expires);
    }
    (Instant::now() < next).then_some(next)
  }
}

#[derive(Debug, Default)]
pub(super) struct Offers {
  interactive: Mutex<()>,
  background: Mutex<()>,
}

struct WaitingNotice(Option<QueuedNotice>);

impl WaitingNotice {
  fn waiting(&mut self) {
    if let Some(notice) = self.0.take() {
      notice.notify();
    }
  }
}

async fn turn<'a>(gate: &'a Mutex<()>, notice: &mut WaitingNotice) -> MutexGuard<'a, ()> {
  if let Ok(turn) = gate.try_lock() {
    turn
  } else {
    notice.waiting();
    gate.lock().await
  }
}

struct InteractiveOffer {
  controller: Arc<AdmissionController>,
}

impl InteractiveOffer {
  fn new(controller: &Arc<AdmissionController>) -> Self {
    let mut state = controller.lock();
    let first = state.pending_interactive == 0;
    state.pending_interactive += 1;
    drop(state);
    let offered = Self {
      controller: Arc::clone(controller),
    };
    if first {
      controller.capacity.send_replace(());
    }
    offered
  }
}

impl Drop for InteractiveOffer {
  fn drop(&mut self) {
    let mut state = self.controller.lock();
    state.pending_interactive -= 1;
    let last = state.pending_interactive == 0;
    drop(state);
    if last {
      self.controller.capacity.send_replace(());
    }
  }
}

impl AdmissionController {
  pub async fn acquire(
    self: &Arc<Self>,
    priority: AdmissionPriority,
    on_queued: QueuedNotice,
  ) -> ProviderPermit {
    let mut notice = WaitingNotice(Some(on_queued));
    match priority {
      AdmissionPriority::Interactive => self.interactive(&mut notice).await,
      AdmissionPriority::Background => self.background(&mut notice).await,
    }
  }

  fn try_offer(self: &Arc<Self>, priority: AdmissionPriority) -> Result<Admission, Wait> {
    let state = self.lock();
    if priority == AdmissionPriority::Background && state.pending_interactive != 0 {
      return Err(Wait::Capacity);
    }
    let ticket = state.live.next;
    if let Some(deadline) = state.pacing_deadline(priority, ticket) {
      return Err(Wait::Until(deadline));
    }
    self
      .admit_locked(priority, state)
      .map_err(|_| Wait::Capacity)
  }

  async fn offer(
    self: &Arc<Self>,
    priority: AdmissionPriority,
    notice: &mut WaitingNotice,
  ) -> Admission {
    loop {
      let mut capacity = self.capacity.subscribe();
      match self.try_offer(priority) {
        Ok(admission) => return admission,
        Err(wait) => {
          notice.waiting();
          wait.resume(&mut capacity).await;
        }
      }
    }
  }

  async fn interactive(self: &Arc<Self>, notice: &mut WaitingNotice) -> ProviderPermit {
    let offered = InteractiveOffer::new(self);
    let turn = turn(&self.offers.interactive, notice).await;
    let admitted = self.offer(AdmissionPriority::Interactive, notice).await;
    drop(offered);
    drop(turn);
    match admitted {
      Admission::Granted(permit) => permit,
      Admission::Queued(waiting) => {
        notice.waiting();
        waiting.await
      }
    }
  }

  async fn background(self: &Arc<Self>, notice: &mut WaitingNotice) -> ProviderPermit {
    let _turn = turn(&self.offers.background, notice).await;
    loop {
      match self.offer(AdmissionPriority::Background, notice).await {
        Admission::Granted(permit) => return permit,
        Admission::Queued(mut waiting) => {
          notice.waiting();
          loop {
            let mut capacity = self.capacity.subscribe();
            let permit = tokio::select! {
              biased;
              permit = poll_fn(|cx| waiting.poll_grant(cx, Collection::BackgroundOffer)) => permit,
              _ = capacity.changed() => continue,
            };
            if let Some(permit) = permit {
              return permit;
            }
            break;
          }
        }
      }
    }
  }
}
