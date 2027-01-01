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

fn snapshot(active: u32, waiting: u32) -> AdmissionSnapshot {
  AdmissionSnapshot {
    active,
    waiting,
    ..AdmissionSnapshot::default()
  }
}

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

#[test]
fn an_uncollected_background_grant_goes_back_to_the_queue() {
  let controller = AdmissionController::new("p", &limits(1, 8));
  let holder = granted(controller.admit(Interactive));
  let mut older = queued(controller.admit(Background));
  let mut newer = queued(controller.admit(Background));
  drop(holder);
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

#[test]
fn a_collected_permit_does_not_poll_or_release_again() {
  let controller = AdmissionController::new("p", &limits(1, 8));
  let holder = granted(controller.admit(Interactive));
  let mut waiting = queued(controller.admit(Interactive));
  assert!(matches!(waiting.state, QueuedState::Waiting { .. }));
  drop(holder);
  let permit = (&mut waiting).now_or_never().expect("the slot moved on");
  assert!(matches!(waiting.state, QueuedState::Collected));
  assert!((&mut waiting).now_or_never().is_none());
  drop(waiting);
  assert_eq!(controller.snapshot(), snapshot(1, 0));
  drop(permit);
  assert_eq!(controller.snapshot(), snapshot(0, 0));
}

#[test]
fn only_provider_rate_limit_evidence_causes_throttling() {
  use eukhe_ai::providers::faux::{faux_assistant_message, FauxAssistantMessageOptions};
  use eukhe_types::pi_ai::{AssistantMessageDiagnostic, DiagnosticKind, StopReason};

  let mut message = faux_assistant_message("", FauxAssistantMessageOptions::default());
  assert_eq!(AdmissionOutcome::of(&message), AdmissionOutcome::Success);
  message.stop_reason = StopReason::Error;
  message.error_message = Some("request 429".to_owned());
  for (details, expected) in [
    (
      serde_json::json!({"status":429}),
      AdmissionOutcome::RateLimited,
    ),
    (
      serde_json::json!({"kind":"rate_limit"}),
      AdmissionOutcome::RateLimited,
    ),
    (
      serde_json::json!({"status":403}),
      AdmissionOutcome::Rejected,
    ),
  ] {
    message.diagnostics = Some(vec![AssistantMessageDiagnostic {
      kind: DiagnosticKind::ProviderStreamFailure,
      error: None,
      details: details.as_object().cloned(),
    }]);
    assert_eq!(AdmissionOutcome::of(&message), expected);
  }
  message.stop_reason = StopReason::Aborted;
  assert_eq!(AdmissionOutcome::of(&message), AdmissionOutcome::Cancelled);
}

#[tokio::test(start_paused = true)]
async fn shared_rate_limit_paces_unlimited_requests_until_success() {
  use tokio::time::{advance, Duration};

  let registry = AdmissionRegistry::default();
  let request = |provider: &str| {
    registry.acquire(AdmissionRequest {
      provider_id: provider.to_owned(),
      priority: Interactive,
      on_queued: QueuedNotice::new(|| {}),
    })
  };
  request("p")
    .await
    .unwrap()
    .finish(AdmissionOutcome::RateLimited);
  let mut probe = Box::pin(request("p"));
  let mut second = Box::pin(request("p"));
  assert!((&mut probe).now_or_never().is_none());
  assert!((&mut second).now_or_never().is_none());
  drop(request("q").now_or_never().unwrap().unwrap());
  assert_eq!(registry.controller("p").snapshot(), snapshot(0, 0));
  advance(Duration::from_secs(1)).await;
  let permit = probe.now_or_never().unwrap().unwrap();
  assert!((&mut second).now_or_never().is_none());
  permit.finish(AdmissionOutcome::Success);
  let next = second.now_or_never().unwrap().unwrap();
  let another = request("p").now_or_never().unwrap().unwrap();
  assert_eq!(registry.controller("p").snapshot(), snapshot(2, 0));
  drop((next, another));
  assert_eq!(registry.controller("p").snapshot(), snapshot(0, 0));
}

#[tokio::test(start_paused = true)]
async fn rate_limit_applies_before_queued_grants_and_cancellation_preserves_fifo() {
  use tokio::time::{advance, Duration};

  let controller = AdmissionController::new("p", &limits(2, 3));
  let acquire = || Box::pin(controller.acquire(Interactive, QueuedNotice::new(|| {})));
  let a = acquire().await;
  let b = acquire().await;
  let mut first = acquire();
  let mut cancelled = acquire();
  let mut last = acquire();
  for waiting in [&mut first, &mut cancelled, &mut last] {
    assert!(waiting.now_or_never().is_none());
  }
  a.finish(AdmissionOutcome::RateLimited);
  b.finish(AdmissionOutcome::Rejected);
  assert!((&mut first).now_or_never().is_none());
  assert!((&mut cancelled).now_or_never().is_none());
  drop(cancelled);
  advance(Duration::from_secs(1)).await;
  assert!((&mut last).now_or_never().is_none());
  let probe = first.now_or_never().unwrap();
  assert!((&mut last).now_or_never().is_none());
  probe.finish(AdmissionOutcome::Success);
  let granted = last.now_or_never().unwrap();
  assert_eq!(controller.snapshot(), snapshot(1, 0));
  drop(granted);
  assert_eq!(controller.snapshot(), snapshot(0, 0));
  let state = controller.lock();
  assert!(state.tokens.is_empty() && state.wakers.is_empty() && state.live.tickets.is_empty());
}

#[tokio::test(start_paused = true)]
async fn repeated_429s_back_off_then_expire_without_a_success() {
  use tokio::time::{advance, Duration, Instant};

  let controller = AdmissionController::new("p", &limits(1, 0));
  let acquire = || controller.acquire(Interactive, QueuedNotice::new(|| {}));
  let mut current = acquire().await;
  for seconds in [1, 2, 4, 8, 8] {
    let before = Instant::now();
    current.finish(AdmissionOutcome::RateLimited);
    current = acquire().await;
    assert_eq!(before.elapsed(), Duration::from_secs(seconds));
  }
  current.finish(AdmissionOutcome::Cancelled);
  advance(Duration::from_secs(30)).await;
  drop(acquire().now_or_never().unwrap());
  drop(acquire().now_or_never().unwrap());
  assert_eq!(controller.snapshot(), snapshot(0, 0));
}

#[test]
fn model_permit_reports_each_completion_or_drop_once() {
  let (tx, rx) = std::sync::mpsc::channel();
  let permit = || {
    let tx = tx.clone();
    ModelPermit::reporting(CancellationToken::new(), move |outcome| {
      tx.send(outcome).unwrap();
    })
  };
  drop(permit());
  permit().finish(AdmissionOutcome::Cancelled);
  permit().finish(AdmissionOutcome::Success);
  assert_eq!(
    rx.try_iter().collect::<Vec<_>>(),
    [
      AdmissionOutcome::Cancelled,
      AdmissionOutcome::Cancelled,
      AdmissionOutcome::Success
    ]
  );
}

#[tokio::test(start_paused = true)]
async fn a_queued_grant_wakes_on_the_pacing_timer_without_further_releases() {
  let controller = AdmissionController::new("p", &limits(1, 1));
  let held = granted(controller.admit(Interactive));
  let mut waiting = queued(controller.admit(Interactive));
  assert!((&mut waiting).now_or_never().is_none());
  let start = tokio::time::Instant::now();
  held.finish(AdmissionOutcome::RateLimited);
  let probe = tokio::time::timeout(std::time::Duration::from_secs(2), waiting)
    .await
    .unwrap();
  assert_eq!(start.elapsed(), std::time::Duration::from_secs(1));
  probe.finish(AdmissionOutcome::Success);
  assert_eq!(controller.snapshot(), snapshot(0, 0));
}

fn failure_feedback(status: u16, retry_after_ms: Option<f64>) -> AdmissionFeedback {
  use eukhe_ai::providers::faux::{faux_assistant_message, FauxAssistantMessageOptions};
  use eukhe_types::pi_ai::{AssistantMessageDiagnostic, DiagnosticKind, StopReason};

  let mut message = faux_assistant_message("", FauxAssistantMessageOptions::default());
  message.stop_reason = StopReason::Error;
  let mut details = serde_json::json!({"status": status});
  if let Some(ms) = retry_after_ms {
    details["retryAfterMs"] = ms.into();
  }
  message.diagnostics = Some(vec![AssistantMessageDiagnostic {
    kind: DiagnosticKind::ProviderStreamFailure,
    error: None,
    details: details.as_object().cloned(),
  }]);
  AdmissionFeedback::of(&message)
}

#[test]
fn retry_after_requires_rate_limit_evidence_and_positive_milliseconds() {
  for hint in [None, Some(0.0), Some(-1.0)] {
    assert_eq!(
      failure_feedback(429, hint),
      AdmissionOutcome::RateLimited.into()
    );
  }
  assert_eq!(
    failure_feedback(403, Some(700.0)),
    AdmissionOutcome::Rejected.into()
  );
  assert_eq!(failure_feedback(429, Some(0.01)).retry_after_ms, Some(1));
  assert_eq!(
    failure_feedback(429, Some(f64::MAX)).retry_after_ms,
    Some(u64::MAX)
  );
}

#[tokio::test(start_paused = true)]
async fn local_feedback_honors_retry_after_then_success_reopens_the_provider() {
  use tokio::time::{Duration, Instant};

  let registry = AdmissionRegistry::default();
  let acquire = || {
    registry.acquire(AdmissionRequest {
      provider_id: "p".to_owned(),
      priority: Interactive,
      on_queued: QueuedNotice::new(|| {}),
    })
  };
  for (hint, delay_ms) in [(None, 1000), (Some(249.5), 250), (Some(2400.1), 2401)] {
    let held = acquire().now_or_never().unwrap().unwrap();
    let start = Instant::now();
    held.finish_feedback(failure_feedback(429, hint));
    let probe = acquire().await.unwrap();
    assert_eq!(start.elapsed(), Duration::from_millis(delay_ms));
    let mut next = Box::pin(acquire());
    assert!((&mut next).now_or_never().is_none());
    probe.finish(AdmissionOutcome::Success);
    drop(next.now_or_never().unwrap().unwrap());
  }
}

#[tokio::test(start_paused = true)]
async fn concurrent_stale_success_does_not_clear_a_newer_retry_after() {
  use tokio::time::{Duration, Instant};

  let controller = AdmissionController::new("p", &limits(2, 0));
  let acquire = || controller.acquire(Interactive, QueuedNotice::new(|| {}));
  let stale = acquire().await;
  let limited = acquire().await;
  let start = Instant::now();
  limited.finish_feedback(failure_feedback(429, Some(500.0)));
  stale.finish(AdmissionOutcome::Success);
  let mut waiting = Box::pin(acquire());
  assert!((&mut waiting).now_or_never().is_none());
  let probe = waiting.await;
  assert_eq!(start.elapsed(), Duration::from_millis(500));
  drop(probe);
}

#[tokio::test(start_paused = true)]
async fn concurrent_stale_rate_limit_does_not_shorten_the_backoff_deadline() {
  use tokio::time::{Duration, Instant};

  let controller = AdmissionController::new("p", &limits(2, 0));
  let acquire = || controller.acquire(Interactive, QueuedNotice::new(|| {}));
  let stale = acquire().await;
  let limited = acquire().await;
  let start = Instant::now();
  limited.finish_feedback(failure_feedback(429, Some(2000.0)));
  stale.finish_feedback(failure_feedback(429, Some(100.0)));
  let mut waiting = Box::pin(acquire());
  assert!((&mut waiting).now_or_never().is_none());
  let probe = waiting.await;
  assert_eq!(start.elapsed(), Duration::from_millis(2000));
  drop(probe);
}

#[tokio::test(start_paused = true)]
async fn capped_retry_after_expires_even_while_unsuccessful_probes_continue() {
  use tokio::time::{Duration, Instant};

  let controller = AdmissionController::new("p", &limits(2, 0));
  let acquire = || controller.acquire(Interactive, QueuedNotice::new(|| {}));
  let start = Instant::now();
  acquire()
    .await
    .finish_feedback(failure_feedback(429, Some(f64::MAX)));
  for second in [8, 16, 24] {
    acquire().await.finish(AdmissionOutcome::Rejected);
    assert_eq!(start.elapsed(), Duration::from_secs(second));
  }
  let first = acquire().await;
  assert_eq!(start.elapsed(), Duration::from_secs(30));
  assert!(matches!(controller.lock().pacing, offer::Pacing::Open));
  let second = acquire().now_or_never().unwrap();
  assert_eq!(controller.snapshot(), snapshot(2, 0));
  drop((first, second));
  assert_eq!(controller.snapshot(), snapshot(0, 0));
}

#[tokio::test(start_paused = true)]
async fn cancelling_the_oldest_paced_grant_preserves_the_next_waiters_turn() {
  use tokio::time::{Duration, Instant};

  let controller = AdmissionController::new("p", &limits(2, 3));
  let acquire = || Box::pin(controller.acquire(Interactive, QueuedNotice::new(|| {})));
  let a = acquire().await;
  let b = acquire().await;
  let mut first = acquire();
  let mut next = acquire();
  let mut last = acquire();
  for waiting in [&mut first, &mut next, &mut last] {
    assert!(waiting.now_or_never().is_none());
  }
  let start = Instant::now();
  a.finish_feedback(failure_feedback(429, Some(125.0)));
  drop(b);
  assert!((&mut first).now_or_never().is_none());
  assert!((&mut next).now_or_never().is_none());
  drop(first);
  assert!((&mut last).now_or_never().is_none());
  let probe = next.await;
  assert_eq!(start.elapsed(), Duration::from_millis(125));
  assert!((&mut last).now_or_never().is_none());
  drop(last);
  assert_eq!(controller.snapshot(), snapshot(1, 0));
  probe.finish(AdmissionOutcome::Cancelled);
  assert_eq!(controller.snapshot(), snapshot(0, 0));
  let state = controller.lock();
  assert!(state.tokens.is_empty() && state.wakers.is_empty() && state.live.tickets.is_empty());
}

#[tokio::test(start_paused = true)]
async fn interactive_offer_withdraws_a_paced_background_grant_and_its_timer() {
  use tokio::time::{advance, Duration};

  let controller = AdmissionController::new("p", &limits(1, 1));
  let held = granted(controller.admit(Interactive));
  let mut background = queued(controller.admit(Background));
  held.finish_feedback(failure_feedback(429, Some(500.0)));
  assert!((&mut background).now_or_never().is_none());
  assert!(matches!(background.state, QueuedState::Paced { .. }));
  let mut interactive = Box::pin(controller.acquire(Interactive, QueuedNotice::new(|| {})));
  assert!((&mut interactive).now_or_never().is_none());
  advance(Duration::from_millis(500)).await;
  let permit = interactive.now_or_never().unwrap();
  assert!((&mut background).now_or_never().is_none());
  assert!(matches!(background.state, QueuedState::Waiting { .. }));
  assert_eq!(controller.snapshot(), classes(1, 0, 0, 1));
  permit.finish(AdmissionOutcome::Success);
  drop(background.now_or_never().unwrap());
  assert_eq!(controller.snapshot(), snapshot(0, 0));
}
