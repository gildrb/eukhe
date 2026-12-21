//! Cancellation-owned offers outside the compiled controller's bounded tickets.
//! FIFO gates serialize only each class's offers. A pending interactive owner
//! remains visible until its core ticket exists, including with a zero queue.

use std::sync::Arc;

use futures::future::poll_fn;
use tokio::sync::{Mutex, MutexGuard};

use super::{Admission, AdmissionController, AdmissionPriority, ProviderPermit, QueuedNotice};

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

/// The count and each background admit/collect decision share the state lock.
/// Dropping an unaccepted offer wakes background work when the last one leaves.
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
  /// Acquire without rejecting saturation. The owning future keeps its fair
  /// offer position; dropping it withdraws any uncollected ticket or grant.
  /// `on_queued` fires once across offer, capacity and core-ticket waits.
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

  async fn interactive(self: &Arc<Self>, notice: &mut WaitingNotice) -> ProviderPermit {
    let offered = InteractiveOffer::new(self);
    let turn = turn(&self.offers.interactive, notice).await;
    let admitted = loop {
      // Subscribe before the offer: a release racing rejection cannot be lost.
      let mut capacity = self.capacity.subscribe();
      if let Ok(admitted) = self.admit(AdmissionPriority::Interactive) {
        break admitted;
      }
      notice.waiting();
      capacity
        .changed()
        .await
        .expect("the controller owns the capacity publisher");
    };
    // The ticket now represents this owner, so no priority visibility gap exists.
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
      let (admitted, mut capacity) = {
        let state = self.lock();
        let capacity = self.capacity.subscribe();
        let admitted = if state.pending_interactive == 0 {
          Some(
            self
              .admit_locked(AdmissionPriority::Background, state)
              .expect("the compiled rule never rejects background tickets"),
          )
        } else {
          None
        };
        (admitted, capacity)
      };
      match admitted {
        None => {
          notice.waiting();
          capacity
            .changed()
            .await
            .expect("the controller owns the capacity publisher");
        }
        Some(Admission::Granted(permit)) => return permit,
        Some(Admission::Queued(mut waiting)) => {
          notice.waiting();
          loop {
            let mut capacity = self.capacity.subscribe();
            let permit = tokio::select! {
              biased;
              permit = poll_fn(|cx| waiting.poll_background(cx)) => permit,
              changed = capacity.changed() => {
                changed.expect("the controller owns the capacity publisher");
                continue;
              }
            };
            match permit {
              Some(permit) => return permit,
              None => break,
            }
          }
          // Leave exactly once before reoffering; never retain a granted slot
          // while an interactive acquisition is outside the ticket queue.
          drop(waiting);
        }
      }
    }
  }
}
