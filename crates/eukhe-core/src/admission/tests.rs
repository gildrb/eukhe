use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use eukhe_types::daemon::AdmissionPriority::{Background, Interactive};

use super::*;

fn limits(limit: u32, max_queued: u32) -> AdmissionLimits {
  AdmissionLimits::new(
    Some(&BTreeMap::from([("p".to_owned(), limit)])),
    Some(max_queued),
  )
}

fn granted(admission: Result<Admission, AdmissionRejected>) -> ProviderPermit {
  match admission.expect("admitted") {
    Admission::Granted(permit) => permit,
    Admission::Queued(_) => panic!("queued, expected an immediate grant"),
  }
}

fn queued(admission: Result<Admission, AdmissionRejected>) -> QueuedPermit {
  match admission.expect("admitted") {
    Admission::Queued(waiting) => waiting,
    Admission::Granted(_) => panic!("granted, expected to wait"),
  }
}

/// Interactive counters only.
fn snapshot(active: u32, waiting: u32) -> AdmissionSnapshot {
  AdmissionSnapshot {
    active,
    waiting,
    ..AdmissionSnapshot::default()
  }
}

/// Interactive, then background counters.
fn classes(
  active: u32,
  waiting: u32,
  background: u32,
  background_waiting: u32,
) -> AdmissionSnapshot {
  AdmissionSnapshot {
    active,
    waiting,
    background_active: background,
    background_waiting,
  }
}

#[test]
fn a_released_slot_goes_to_the_oldest_waiter() {
  let controller = AdmissionController::new("p", &limits(1, 8));
  let holder = granted(controller.admit(Interactive));
  let mut first = queued(controller.admit(Interactive));
  let mut second = queued(controller.admit(Interactive));
  assert!((&mut first).now_or_never().is_none());
  assert!((&mut second).now_or_never().is_none());

  drop(holder);
  // A new arrival cannot overtake the queue.
  let mut late = queued(controller.admit(Interactive));
  assert!((&mut second).now_or_never().is_none());
  let first_permit = (&mut first)
    .now_or_never()
    .expect("the oldest waiter is granted");
  assert_eq!(controller.snapshot(), snapshot(1, 2));

  drop(first_permit);
  assert!((&mut late).now_or_never().is_none());
  let _second_permit = (&mut second).now_or_never().expect("then the next one");
  assert_eq!(controller.snapshot(), snapshot(1, 1));
}

#[test]
fn a_granted_but_uncollected_permit_passes_on_when_dropped() {
  let controller = AdmissionController::new("p", &limits(1, 8));
  let holder = granted(controller.admit(Interactive));
  let granted_late = queued(controller.admit(Interactive));
  let mut next = queued(controller.admit(Interactive));
  drop(holder);
  // The grant landed on `granted_late`, which is dropped before polling.
  drop(granted_late);
  let _permit = (&mut next).now_or_never().expect("the slot moved on");
  assert_eq!(controller.snapshot(), snapshot(1, 0));
}

#[test]
fn zero_means_unlimited_and_the_queue_default_applies() {
  let limits = AdmissionLimits::new(
    Some(&BTreeMap::from([
      ("zero".to_owned(), 0),
      ("four".to_owned(), 4),
    ])),
    None,
  );
  assert_eq!(
    (
      limits.max_in_flight("zero"),
      limits.max_in_flight("four"),
      limits.max_queued()
    ),
    (None, NonZeroU32::new(4), 64)
  );
}

/// Background requests take slots under the same limit: past it they
/// wait, oldest first, and `providerMaxQueued` never rejects them.
/// An interactive request takes back every background slot at once, so it
/// is admitted even when background requests fill the limit; the
/// preempted permits' slots are gone already, so dropping them frees
/// nothing more.
#[test]
fn an_interactive_request_preempts_every_background_permit() {
  let controller = AdmissionController::new("p", &limits(2, 8));
  let first = granted(controller.admit(Background));
  let second = granted(controller.admit(Background));
  let preemptions = [first.preemption(), second.preemption()];
  let interactive = granted(controller.admit(Interactive));
  assert_eq!(
    (
      preemptions.each_ref().map(CancellationToken::is_cancelled),
      interactive.preemption().is_cancelled(),
      controller.snapshot()
    ),
    ([true, true], false, classes(1, 0, 0, 0))
  );
  drop((first, second));
  let _another = granted(controller.admit(Interactive));
  let _waiting = queued(controller.admit(Interactive));
  assert_eq!(controller.snapshot(), classes(2, 1, 0, 0));
}

/// An interactive request preempts running background requests only on a
/// provider with an in-flight limit, where it might otherwise wait for
/// their slots. An unlimited provider has a slot for every request, so
/// there a preemption would only send the background request again: it
/// keeps its slot and finishes, and only new background requests wait
/// while the interactive one runs.
#[test]
fn only_a_limited_provider_preempts_a_running_background_request() {
  let unlimited = AdmissionController::new("p", &limits(0, 8));
  let running = granted(unlimited.admit(Background));
  let _session = granted(unlimited.admit(Interactive));
  let _later = queued(unlimited.admit(Background));
  let limited = AdmissionController::new("p", &limits(2, 8));
  let preempted = granted(limited.admit(Background));
  let _limited_session = granted(limited.admit(Interactive));
  assert_eq!(
    (
      running.preemption().is_cancelled(),
      unlimited.snapshot(),
      preempted.preemption().is_cancelled(),
      limited.snapshot()
    ),
    (false, classes(1, 0, 1, 1), true, classes(1, 0, 0, 0))
  );
}

/// A background request waits while an interactive request of its
/// provider holds a slot (even with room to spare) or waits for one, and
/// gets its slot once none does.
/// At a limit of one (a server that runs one request at a time), the
/// rounds of a turn keep the slot: a waiting round gets it before any
/// background request, the compactor gets it only between rounds, and the
/// next round takes it back from the compactor at once.
/// A background grant its waiter has not collected yet goes back to the
/// head of the background queue when an interactive request comes.
#[test]
fn an_uncollected_background_grant_goes_back_to_the_queue() {
  let controller = AdmissionController::new("p", &limits(1, 8));
  let holder = granted(controller.admit(Interactive));
  let mut older = queued(controller.admit(Background));
  let mut newer = queued(controller.admit(Background));
  drop(holder);
  // The grant landed on `older`; an interactive request takes it back.
  let interactive = granted(controller.admit(Interactive));
  assert_eq!(controller.snapshot(), classes(1, 0, 0, 2));
  assert!((&mut older).now_or_never().is_none());
  drop(interactive);
  assert!((&mut newer).now_or_never().is_none());
  let permit = (&mut older).now_or_never().expect("still the oldest");
  assert_eq!(
    (permit.preemption().is_cancelled(), controller.snapshot()),
    (false, classes(0, 0, 1, 1))
  );
}

#[tokio::test]
async fn local_admission_notifies_only_requests_that_wait() {
  let registry = Arc::new(AdmissionRegistry::default());
  let admission =
    AdmissionHandle::new(Arc::new(LocalAdmission::new(Arc::clone(&registry), || {
      limits(1, 8)
    })));
  let notices = Arc::new(AtomicUsize::new(0));
  let request = |notices: &Arc<AtomicUsize>| {
    let notices = Arc::clone(notices);
    AdmissionRequest {
      provider_id: "p".to_owned(),
      priority: Interactive,
      on_queued: QueuedNotice::new(move || {
        notices.fetch_add(1, Ordering::SeqCst);
      }),
    }
  };
  let first = admission
    .acquire(request(&notices))
    .await
    .expect("a free slot");
  assert_eq!(notices.load(Ordering::SeqCst), 0);
  let mut second = admission.acquire(request(&notices));
  assert!((&mut second).now_or_never().is_none());
  assert_eq!(notices.load(Ordering::SeqCst), 1);
  drop(first);
  let _second = second.await.expect("granted after the release");
  assert_eq!(registry.controller("p").snapshot(), snapshot(1, 0));
}

/// A background model permit learns of its preemption.
#[tokio::test]
async fn a_preempted_model_permit_says_so() {
  let admission = AdmissionHandle::new(Arc::new(LocalAdmission::new(
    Arc::new(AdmissionRegistry::default()),
    || limits(1, 8),
  )));
  let request = |priority| AdmissionRequest {
    provider_id: "p".to_owned(),
    priority,
    on_queued: QueuedNotice::new(|| {}),
  };
  let background = admission
    .acquire(request(Background))
    .await
    .expect("a free slot");
  assert!(background.preempted().now_or_never().is_none());
  let interactive = admission
    .acquire(request(Interactive))
    .now_or_never()
    .expect("admitted at once")
    .expect("a slot");
  assert_eq!(
    (
      background.preempted().now_or_never(),
      interactive.preempted().now_or_never()
    ),
    (Some(()), None)
  );
}

#[tokio::test]
async fn local_admission_waits_outside_a_zero_length_ticket_queue() {
  let registry = Arc::new(AdmissionRegistry::default());
  let admission =
    AdmissionHandle::new(Arc::new(LocalAdmission::new(Arc::clone(&registry), || {
      limits(1, 0)
    })));
  let request = || AdmissionRequest {
    provider_id: "p".to_owned(),
    priority: Interactive,
    on_queued: QueuedNotice::new(|| {}),
  };
  let held = admission.acquire(request()).await.unwrap();
  let mut waiting = admission.acquire(request());
  assert!((&mut waiting).now_or_never().is_none());
  assert_eq!(registry.controller("p").snapshot(), snapshot(1, 0));
  drop(held);
  let permit = waiting.await.unwrap();
  assert_eq!(registry.controller("p").snapshot(), snapshot(1, 0));
  drop(permit);
  assert_eq!(registry.controller("p").snapshot(), snapshot(0, 0));
}

#[test]
fn bounded_controller_rejection_does_not_wake_capacity_on_ticket_numbering() {
  let controller = AdmissionController::new("p", &limits(1, 0));
  let _held = granted(controller.admit(Interactive));
  let capacity = controller.capacity.subscribe();
  let rejected = controller.admit(Interactive).err().unwrap();
  assert_eq!(rejected.queue_limit, 0);
  assert!(!capacity.has_changed().unwrap());
  assert_eq!(controller.snapshot(), snapshot(1, 0));
}

#[tokio::test]
async fn overflow_offers_preserve_fifo_and_bounded_tickets_when_a_waiter_drops() {
  for queue_limit in [0, 1] {
    let controller = AdmissionController::new("p", &limits(1, queue_limit));
    let held = granted(controller.admit(Interactive));
    let notices = Arc::new(AtomicUsize::new(0));
    let acquire = || {
      let notices = Arc::clone(&notices);
      controller.acquire(
        Interactive,
        QueuedNotice::new(move || {
          notices.fetch_add(1, Ordering::SeqCst);
        }),
      )
    };
    let mut first = Box::pin(acquire());
    let mut abandoned = Box::pin(acquire());
    let mut last = Box::pin(acquire());
    assert!((&mut first).now_or_never().is_none());
    assert!((&mut abandoned).now_or_never().is_none());
    assert!((&mut last).now_or_never().is_none());
    assert_eq!(controller.snapshot(), snapshot(1, queue_limit));
    assert_eq!(notices.load(Ordering::SeqCst), 3);
    drop(abandoned);
    drop(held);
    let first = first.await;
    assert!((&mut last).now_or_never().is_none());
    assert_eq!(controller.snapshot(), snapshot(1, queue_limit));
    drop(first);
    drop(last.await);
    assert_eq!(notices.load(Ordering::SeqCst), 3);
    assert_eq!(controller.snapshot(), snapshot(0, 0));
    assert_eq!(controller.lock().pending_interactive, 0);
  }
}

#[tokio::test]
async fn dropping_a_granted_but_uncollected_acquisition_releases_the_next_offer() {
  let controller = AdmissionController::new("p", &limits(1, 1));
  let held = granted(controller.admit(Interactive));
  let mut first = Box::pin(controller.acquire(Interactive, QueuedNotice::new(|| {})));
  let mut next = Box::pin(controller.acquire(Interactive, QueuedNotice::new(|| {})));
  assert!((&mut first).now_or_never().is_none());
  assert!((&mut next).now_or_never().is_none());
  drop(held);
  drop(first);
  drop(next.await);
  assert_eq!(controller.snapshot(), snapshot(0, 0));
  assert_eq!(controller.lock().pending_interactive, 0);
}

#[tokio::test]
async fn a_release_inside_the_queue_notice_is_not_lost_before_capacity_wait() {
  let controller = AdmissionController::new("p", &limits(1, 0));
  let held = granted(controller.admit(Interactive));
  let permit = controller
    .acquire(Interactive, QueuedNotice::new(move || drop(held)))
    .now_or_never()
    .expect("the release happened after subscription, before the wait");
  drop(permit);
  assert_eq!(controller.snapshot(), snapshot(0, 0));
}

#[tokio::test]
async fn applying_limits_wakes_an_outer_offer_without_a_provider_release() {
  let controller = AdmissionController::new("p", &limits(1, 0));
  let held = granted(controller.admit(Interactive));
  let mut waiting = Box::pin(controller.acquire(Interactive, QueuedNotice::new(|| {})));
  assert!((&mut waiting).now_or_never().is_none());
  controller.set_limits(&limits(2, 0));
  let admitted = waiting.await;
  assert_eq!(controller.snapshot(), snapshot(2, 0));
  drop((held, admitted));
  assert_eq!(controller.snapshot(), snapshot(0, 0));
}

#[tokio::test]
async fn zero_queue_interactive_offer_wins_over_an_already_granted_background_waiter() {
  let controller = AdmissionController::new("p", &limits(1, 0));
  let held = granted(controller.admit(Interactive));
  let mut background = Box::pin(controller.acquire(Background, QueuedNotice::new(|| {})));
  assert!((&mut background).now_or_never().is_none());
  let mut interactive = Box::pin(controller.acquire(Interactive, QueuedNotice::new(|| {})));
  assert!((&mut interactive).now_or_never().is_none());
  drop(held);
  // Deliberately poll background first after the pure controller granted it.
  // It must withdraw that provisional grant, not return a dispatchable permit.
  assert!((&mut background).now_or_never().is_none());
  assert_eq!(controller.snapshot(), classes(0, 0, 0, 0));
  let foreground = interactive.await;
  assert!((&mut background).now_or_never().is_none());
  assert_eq!(controller.snapshot(), classes(1, 0, 0, 1));
  drop(foreground);
  drop(background.await);
  assert_eq!(controller.snapshot(), classes(0, 0, 0, 0));
}

#[tokio::test]
async fn cancelling_the_last_outer_interactive_offer_wakes_withdrawn_background_work() {
  let controller = AdmissionController::new("p", &limits(1, 0));
  let held = granted(controller.admit(Interactive));
  let mut background = Box::pin(controller.acquire(Background, QueuedNotice::new(|| {})));
  assert!((&mut background).now_or_never().is_none());
  let mut interactive = Box::pin(controller.acquire(Interactive, QueuedNotice::new(|| {})));
  assert!((&mut interactive).now_or_never().is_none());
  assert!((&mut background).now_or_never().is_none());
  assert_eq!(controller.snapshot(), classes(1, 0, 0, 0));
  drop(interactive);
  assert!((&mut background).now_or_never().is_none());
  assert_eq!(controller.snapshot(), classes(1, 0, 0, 1));
  drop(held);
  drop(background.await);
  assert_eq!(controller.lock().pending_interactive, 0);
}

#[tokio::test]
async fn a_full_provider_offer_does_not_block_another_provider() {
  let p = AdmissionController::new("p", &limits(1, 0));
  let q = AdmissionController::new("q", &limits(1, 0));
  let held = granted(p.admit(Interactive));
  let mut waiting = Box::pin(p.acquire(Interactive, QueuedNotice::new(|| {})));
  assert!((&mut waiting).now_or_never().is_none());
  let independent = q
    .acquire(Interactive, QueuedNotice::new(|| {}))
    .now_or_never()
    .expect("offer gates belong to their provider");
  drop((waiting, held, independent));
  assert_eq!(p.snapshot(), snapshot(0, 0));
  assert_eq!(q.snapshot(), snapshot(0, 0));
}
