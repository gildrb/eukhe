use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eukhe_ai::api::StreamFn;
use eukhe_ai::models::{create_models, CreateModelsOptions};
use eukhe_ai::providers::faux::{
  faux_assistant_message, faux_provider, FauxAssistantMessageOptions, RegisterFauxProviderOptions,
};
use eukhe_ai::types::{ProviderStreamOptions, SimpleStreamOptions};
use eukhe_ai::utils::event_stream::AssistantMessageEventStream;
use eukhe_chord::context::AbortController;
use eukhe_types::daemon::agent_roster::ModelAdmission;
use eukhe_types::daemon::AdmissionPriority;
use eukhe_types::pi_ai::{
  Api, AssistantMessageDiagnostic, AssistantMessageEvent, DiagnosticKind, DoneReason, ErrorReason,
  Model, ModelCost, ProviderId, StopReason, TranscriptContext,
};
use futures::{FutureExt as _, StreamExt as _};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

use super::{gate_stream_fn, wrap_models_with_admission, AdmissionGate, AdmissionStateSink};
use crate::session::admission::{
  AdmissionError, AdmissionFeedback, AdmissionHandle, AdmissionOutcome, AdmissionRegistry,
  AdmissionRequest, LocalAdmission, ModelPermit, ProviderAdmission, QueuedNotice,
};
use crate::session::settings::EukheSettings;

fn settings(document: &serde_json::Value) -> (Arc<EukheSettings>, TempDir) {
  let dir = TempDir::new().unwrap();
  let agent_dir = dir.path().join("agent");
  let cwd = dir.path().join("work");
  std::fs::create_dir_all(&agent_dir).unwrap();
  std::fs::create_dir_all(&cwd).unwrap();
  std::fs::write(agent_dir.join("settings.json"), document.to_string()).unwrap();
  (Arc::new(EukheSettings::new(cwd, agent_dir)), dir)
}

#[derive(Default)]
struct Provider {
  in_flight: AtomicUsize,
  peak: AtomicUsize,
  calls: AtomicUsize,
  open: Mutex<Vec<AssistantMessageEventStream>>,
}

impl Provider {
  fn stream_fn(self: &Arc<Self>) -> StreamFn {
    let provider = Arc::clone(self);
    Arc::new(move |_model, _context, _options| {
      provider.calls.fetch_add(1, Ordering::SeqCst);
      let now = provider.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
      provider.peak.fetch_max(now, Ordering::SeqCst);
      let stream = AssistantMessageEventStream::new();
      provider.open.lock().unwrap().push(stream.clone());
      stream
    })
  }

  fn finish_one(&self) {
    let stream = self.open.lock().unwrap().remove(0);
    self.in_flight.fetch_sub(1, Ordering::SeqCst);
    stream.push(AssistantMessageEvent::Done {
      reason: DoneReason::Stop,
      message: faux_assistant_message(
        "done",
        FauxAssistantMessageOptions {
          timestamp: Some(0),
          ..Default::default()
        },
      ),
    });
    stream.end(None);
  }
}

fn recording_sink() -> (AdmissionStateSink, Arc<Mutex<Vec<Option<ModelAdmission>>>>) {
  let seen = Arc::new(Mutex::new(Vec::new()));
  let sink_seen = Arc::clone(&seen);
  let sink: AdmissionStateSink = Arc::new(move |state| sink_seen.lock().unwrap().push(state));
  (sink, seen)
}

fn model(provider: &str) -> Model {
  Model {
    id: "m".into(),
    name: "m".into(),
    api: Api::parse("test"),
    provider: ProviderId::parse(provider),
    base_url: "http://localhost:0".to_string(),
    input: Vec::new(),
    input_limits: None,
    cost: ModelCost::default(),
    headers: None,
    model_type: None,
    reasoning: false,
    thinking_level_map: None,
    prompt_cache: None,
    context_window: 1,
    max_tokens: 1,
    sampling_params: None,
    sampling_params_by_thinking_level: None,
    compat: None,
    featured: None,
  }
}

fn call(
  stream: &StreamFn,
  provider: &str,
  options: ProviderStreamOptions,
) -> AssistantMessageEventStream {
  stream(
    &model(provider),
    &TranscriptContext::from_normalized_messages(Vec::new()),
    options,
  )
}

async fn settle() {
  for _ in 0..50 {
    tokio::task::yield_now().await;
  }
}

#[tokio::test]
async fn sessions_share_the_limit_and_a_waiting_session_reports_queued() {
  let (settings, _dir) = settings(&serde_json::json!({ "providerMaxInFlight": { "test": 1 } }));
  let registry = Arc::new(AdmissionRegistry::default());
  let limits_settings = Arc::clone(&settings);
  let admission = AdmissionHandle::new(Arc::new(LocalAdmission::new(registry, move || {
    limits_settings.manager().get_admission_limits()
  })));
  let provider = Arc::new(Provider::default());
  let (sink_a, seen_a) = recording_sink();
  let (sink_b, seen_b) = recording_sink();
  let gate_a = AdmissionGate::new(admission.clone(), Arc::clone(&settings), Some(sink_a));
  let gate_b = AdmissionGate::new(admission, Arc::clone(&settings), Some(sink_b));
  let stream_a = gate_stream_fn(gate_a, "test".to_owned(), provider.stream_fn());
  let stream_b = gate_stream_fn(gate_b, "test".to_owned(), provider.stream_fn());

  let first = call(&stream_a, "test", ProviderStreamOptions::default());
  settle().await;
  let second = call(&stream_b, "test", ProviderStreamOptions::default());
  let third = call(&stream_a, "test", ProviderStreamOptions::default());
  settle().await;
  assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
  assert_eq!(*seen_b.lock().unwrap(), vec![Some(ModelAdmission::Queued)]);

  provider.finish_one();
  assert_eq!(first.result().await.stop_reason, StopReason::Stop);
  settle().await;
  provider.finish_one();
  assert_eq!(second.result().await.stop_reason, StopReason::Stop);
  settle().await;
  provider.finish_one();
  assert_eq!(third.result().await.stop_reason, StopReason::Stop);
  settle().await;

  assert_eq!(
    (
      provider.calls.load(Ordering::SeqCst),
      provider.peak.load(Ordering::SeqCst)
    ),
    (3, 1)
  );
  assert_eq!(
    *seen_a.lock().unwrap(),
    vec![
      Some(ModelAdmission::Generating),
      Some(ModelAdmission::Queued),
      Some(ModelAdmission::Generating),
      None
    ]
  );
  assert_eq!(
    *seen_b.lock().unwrap(),
    vec![
      Some(ModelAdmission::Queued),
      Some(ModelAdmission::Generating),
      None
    ]
  );
}

#[tokio::test]
async fn an_unlimited_provider_admits_every_request_at_once() {
  let (settings, _dir) = settings(&serde_json::json!({ "providerMaxInFlight": { "test": 1 } }));
  let limits_settings = Arc::clone(&settings);
  let admission = AdmissionHandle::new(Arc::new(LocalAdmission::new(
    Arc::new(AdmissionRegistry::default()),
    move || limits_settings.manager().get_admission_limits(),
  )));
  let provider = Arc::new(Provider::default());
  let (sink, seen) = recording_sink();
  let gate = AdmissionGate::new(admission, settings, Some(sink));
  let stream = gate_stream_fn(gate, "other".to_owned(), provider.stream_fn());
  let streams: Vec<AssistantMessageEventStream> = (0..3)
    .map(|_| call(&stream, "other", ProviderStreamOptions::default()))
    .collect();
  settle().await;
  let peak = provider.peak.load(Ordering::SeqCst);
  for stream in streams {
    provider.finish_one();
    assert_eq!(stream.result().await.stop_reason, StopReason::Stop);
  }
  settle().await;
  assert_eq!(
    (peak, seen.lock().unwrap().clone()),
    (3, vec![Some(ModelAdmission::Generating), None])
  );
}

struct Unreachable;

impl ProviderAdmission for Unreachable {
  fn acquire(
    &self,
    request: AdmissionRequest,
  ) -> impl Future<Output = Result<ModelPermit, AdmissionError>> + Send {
    std::future::ready(Err(AdmissionError::Unavailable {
      provider_id: request.provider_id,
      reason: "down".to_owned(),
    }))
  }
}

#[tokio::test]
async fn without_an_authority_only_an_unlimited_provider_is_served() {
  let (settings, _dir) = settings(&serde_json::json!({ "providerMaxInFlight": { "test": 1 } }));
  let provider = Arc::new(Provider::default());
  let gate = AdmissionGate::new(AdmissionHandle::new(Arc::new(Unreachable)), settings, None);
  let unlimited = gate_stream_fn(Arc::clone(&gate), "other".to_owned(), provider.stream_fn());
  let limited = gate_stream_fn(gate, "test".to_owned(), provider.stream_fn());
  let served = call(&unlimited, "other", ProviderStreamOptions::default());
  let refused = call(&limited, "test", ProviderStreamOptions::default())
    .result()
    .await;
  settle().await;
  provider.finish_one();
  assert_eq!(
    (
      served.result().await.stop_reason,
      refused.stop_reason,
      refused.error_message,
      provider.calls.load(Ordering::SeqCst)
    ),
    (
      StopReason::Stop,
      StopReason::Error,
      Some("provider admission for test is unavailable: down".to_owned()),
      1
    )
  );
}

#[tokio::test]
async fn an_abort_while_queued_fails_the_request_without_a_slot() {
  let (settings, _dir) = settings(&serde_json::json!({ "providerMaxInFlight": { "test": 1 } }));
  let limits_settings = Arc::clone(&settings);
  let admission = AdmissionHandle::new(Arc::new(LocalAdmission::new(
    Arc::new(AdmissionRegistry::default()),
    move || limits_settings.manager().get_admission_limits(),
  )));
  let provider = Arc::new(Provider::default());
  let (sink, seen) = recording_sink();
  let gate = AdmissionGate::new(admission, settings, Some(sink));
  let stream = gate_stream_fn(gate, "test".to_owned(), provider.stream_fn());
  let held = call(&stream, "test", ProviderStreamOptions::default());
  settle().await;
  let controller = AbortController::new();
  let mut options = ProviderStreamOptions::default();
  options.stream.request.signal = Some(controller.signal());
  let waiting = call(&stream, "test", options);
  settle().await;
  controller.abort(None);
  let aborted = waiting.result().await;
  assert_eq!(
    (aborted.stop_reason, aborted.error_message.as_deref()),
    (StopReason::Aborted, Some("Request was aborted"))
  );
  provider.finish_one();
  held.result().await;
  settle().await;
  assert_eq!(
    (
      provider.calls.load(Ordering::SeqCst),
      seen.lock().unwrap().clone()
    ),
    (1, vec![Some(ModelAdmission::Generating), None])
  );
}

#[tokio::test]
async fn a_full_queue_waits_without_sending_or_failing_the_model_request() {
  tokio::time::timeout(Duration::from_secs(1), async {
    let (settings, _dir) = settings(&serde_json::json!({
      "providerMaxInFlight": { "test": 1 },
      "providerMaxQueued": 0,
    }));
    let limits_settings = Arc::clone(&settings);
    let admission = AdmissionHandle::new(Arc::new(LocalAdmission::new(
      Arc::new(AdmissionRegistry::default()),
      move || limits_settings.manager().get_admission_limits(),
    )));
    let held = admission
      .acquire(AdmissionRequest {
        provider_id: "test".to_owned(),
        priority: AdmissionPriority::Interactive,
        on_queued: QueuedNotice::new(|| {}),
      })
      .await
      .unwrap();
    let provider = Arc::new(Provider::default());
    let (states, mut state) = tokio::sync::watch::channel(None);
    let sink: AdmissionStateSink = Arc::new(move |current| {
      let _ = states.send_replace(current);
    });
    let gate = AdmissionGate::new(admission, settings, Some(sink));
    let (started, mut starts) = tokio::sync::mpsc::channel(1);
    let inner = provider.stream_fn();
    let row: StreamFn = Arc::new(move |model, context, options| {
      let stream = inner(model, context, options);
      started.try_send(()).unwrap();
      stream
    });
    let stream = gate_stream_fn(gate, "test".to_owned(), row);
    let waiting = call(&stream, "test", ProviderStreamOptions::default());
    drop(
      state
        .wait_for(|state| *state == Some(ModelAdmission::Queued))
        .await
        .unwrap(),
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    assert!(waiting.result().now_or_never().is_none());
    drop(held);
    starts.recv().await.unwrap();
    provider.finish_one();
    assert_eq!(waiting.into_result().await.stop_reason, StopReason::Stop);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    assert_eq!(provider.peak.load(Ordering::SeqCst), 1);
  })
  .await
  .expect("a saturated queue retains the request until admission");
}

struct LegacyQueueFull;

impl ProviderAdmission for LegacyQueueFull {
  fn acquire(
    &self,
    request: AdmissionRequest,
  ) -> impl Future<Output = Result<ModelPermit, AdmissionError>> + Send {
    std::future::ready(Err(AdmissionError::QueueFull(
      crate::session::admission::AdmissionRejected {
        provider_id: request.provider_id,
        queue_limit: 0,
      },
    )))
  }
}

#[tokio::test]
async fn a_legacy_queue_rejection_has_local_capacity_identity_not_provider_quota() {
  let (settings, _dir) = settings(&serde_json::json!({ "providerMaxInFlight": { "test": 1 } }));
  let provider = Arc::new(Provider::default());
  let gate = AdmissionGate::new(
    AdmissionHandle::new(Arc::new(LegacyQueueFull)),
    settings,
    None,
  );
  let stream = gate_stream_fn(gate, "test".to_owned(), provider.stream_fn());
  let error = call(&stream, "test", ProviderStreamOptions::default())
    .into_result()
    .await;
  assert!(crate::session::admission::is_admission_capacity_failure(
    &error
  ));
  assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_late_provider_cannot_spend_before_admission_even_without_a_local_limit() {
  for limits in [serde_json::json!({ "test": 1 }), serde_json::json!({})] {
    let (settings, dir) = settings(&serde_json::json!({ "providerMaxInFlight": limits }));
    let models = create_models(CreateModelsOptions::default());
    let gate = AdmissionGate::new(
      AdmissionHandle::new(Arc::new(LegacyQueueFull)),
      settings,
      None,
    );
    wrap_models_with_admission(
      &models,
      &gate,
      &crate::budget::BudgetGate::side(dir.path(), "late"),
    );
    let faux = faux_provider(RegisterFauxProviderOptions {
      provider: Some("test".to_owned()),
      ..RegisterFauxProviderOptions::default()
    });
    models.set_provider(faux.provider.clone());
    faux.set_responses(vec![faux_assistant_message(
      "should not send",
      FauxAssistantMessageOptions::default(),
    )
    .into()]);
    let reply = models
      .stream_simple(
        &faux.get_model(),
        eukhe_types::pi_ai::Context::default(),
        SimpleStreamOptions::default().into(),
      )
      .into_result()
      .await;
    assert!(crate::session::admission::is_admission_capacity_failure(
      &reply
    ));
    assert_eq!(faux.get_pending_response_count(), 1);
  }
}

#[tokio::test(start_paused = true)]
async fn a_queue_longer_than_the_idle_deadline_is_not_a_stall() {
  let faux = faux_provider(RegisterFauxProviderOptions {
    provider: Some("test".to_owned()),
    ..RegisterFauxProviderOptions::default()
  });
  let (settings, dir) = settings(&serde_json::json!({ "providerMaxInFlight": { "test": 1 } }));
  let limits_settings = Arc::clone(&settings);
  let admission = AdmissionHandle::new(Arc::new(LocalAdmission::new(
    Arc::new(AdmissionRegistry::default()),
    move || limits_settings.manager().get_admission_limits(),
  )));
  let models = create_models(CreateModelsOptions::default());
  models.set_provider(faux.provider.clone());
  wrap_models_with_admission(
    &models,
    &AdmissionGate::new(admission.clone(), settings, None),
    &crate::budget::BudgetGate::side(dir.path(), "idle"),
  );
  faux.set_responses(vec![faux_assistant_message(
    "hi",
    FauxAssistantMessageOptions::default(),
  )
  .into()]);
  let held = admission
    .acquire(AdmissionRequest {
      provider_id: "test".to_owned(),
      priority: AdmissionPriority::Interactive,
      on_queued: QueuedNotice::new(|| {}),
    })
    .await
    .unwrap();
  let mut options = SimpleStreamOptions::default();
  options.stream.request.stream_idle_timeout_ms = Some(1_000.0);
  let queued = models.stream_simple(
    &faux.get_model(),
    serde_json::from_value(serde_json::json!({ "messages": [] })).unwrap(),
    options.into(),
  );
  tokio::time::sleep(Duration::from_secs(5)).await;
  drop(held);
  let answered = queued.result().await;
  assert_eq!(
    (answered.stop_reason, answered.error_message),
    (StopReason::Stop, None)
  );
}

#[tokio::test]
async fn cancellation_at_handoff_never_starts_the_provider() {
  for limits in [serde_json::json!({ "test": 1 }), serde_json::json!({})] {
    let (settings, _dir) = settings(&serde_json::json!({ "providerMaxInFlight": limits }));
    let parent = AbortController::new();
    let mut options = ProviderStreamOptions::default();
    options.stream.request.signal = Some(parent.signal());
    let sink: AdmissionStateSink = Arc::new(move |state| {
      if state == Some(ModelAdmission::Generating) {
        parent.abort(None);
      }
    });
    let admission = AdmissionHandle::new(Arc::new(LocalAdmission::new(
      Arc::new(AdmissionRegistry::default()),
      crate::session::admission::AdmissionLimits::default,
    )));
    let provider = Arc::new(Provider::default());
    let gate = AdmissionGate::new(admission, settings, Some(sink));
    let stream = gate_stream_fn(gate, "test".to_owned(), provider.stream_fn());
    let reply = call(&stream, "test", options).into_result().await;
    assert_eq!(reply.stop_reason, StopReason::Aborted);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
  }
}

#[tokio::test]
async fn result_only_consumers_receive_explicit_terminal_results() {
  tokio::time::timeout(Duration::from_secs(1), async {
    for limited in [true, false] {
      let mut gate = ParkedGate::new(limited);
      let result = gate.call().into_result();
      let parked = gate.requests.recv().await.unwrap();
      let message = faux_assistant_message(
        "result without events",
        FauxAssistantMessageOptions {
          timestamp: Some(0),
          ..Default::default()
        },
      );
      parked.sink.end(Some(message.clone()));
      assert_eq!(result.await, message);
      gate.state(None).await;
      assert!(gate.requests.try_recv().is_err());
    }
  })
  .await
  .expect("an explicit inner result is forwarded without requiring an event");
}

#[derive(Debug)]
struct ParkedRequest {
  signal: eukhe_chord::context::AbortSignal,
  sink: AssistantMessageEventStream,
}

struct ParkedGate {
  stream: StreamFn,
  requests: tokio::sync::mpsc::Receiver<ParkedRequest>,
  states: tokio::sync::watch::Receiver<Option<ModelAdmission>>,
  admission: AdmissionHandle,
  _dir: TempDir,
}

impl ParkedGate {
  fn new(limited: bool) -> Self {
    let document = if limited {
      serde_json::json!({ "providerMaxInFlight": { "test": 1 } })
    } else {
      serde_json::json!({})
    };
    let (settings, dir) = settings(&document);
    let limits_settings = Arc::clone(&settings);
    let admission = AdmissionHandle::new(Arc::new(LocalAdmission::new(
      Arc::new(AdmissionRegistry::default()),
      move || limits_settings.manager().get_admission_limits(),
    )));
    Self::with_admission(settings, dir, admission)
  }

  fn with_admission(
    settings: Arc<EukheSettings>,
    dir: TempDir,
    admission: AdmissionHandle,
  ) -> Self {
    let (states, state_receiver) = tokio::sync::watch::channel(None);
    let sink: AdmissionStateSink = Arc::new(move |state| {
      let _ = states.send_replace(state);
    });
    let gate = AdmissionGate::new(admission.clone(), settings, Some(sink));
    let (started, requests) = tokio::sync::mpsc::channel(1);
    let provider: StreamFn = Arc::new(move |_, _, options| {
      let stream = AssistantMessageEventStream::new();
      started
        .try_send(ParkedRequest {
          signal: options
            .stream
            .request
            .signal
            .expect("the gate owns cancellation"),
          sink: stream.clone(),
        })
        .expect("each provider start is observed before the next");
      stream
    });
    Self {
      stream: gate_stream_fn(gate, "test".to_owned(), provider),
      requests,
      states: state_receiver,
      admission,
      _dir: dir,
    }
  }

  fn call(&self) -> AssistantMessageEventStream {
    call(&self.stream, "test", ProviderStreamOptions::default())
  }

  async fn state(&mut self, expected: Option<ModelAdmission>) {
    loop {
      if *self.states.borrow_and_update() == expected {
        return;
      }
      self.states.changed().await.unwrap();
    }
  }
}

impl ParkedRequest {
  fn finish(&self) {
    self.sink.push(AssistantMessageEvent::Done {
      reason: DoneReason::Stop,
      message: faux_assistant_message(
        "done",
        FauxAssistantMessageOptions {
          timestamp: Some(0),
          ..Default::default()
        },
      ),
    });
  }
}

#[tokio::test]
async fn dropping_the_sole_consumer_releases_a_parked_provider_slot() {
  tokio::time::timeout(Duration::from_secs(1), async {
    let mut gate = ParkedGate::new(true);
    let parent = AbortController::new();
    let mut options = ProviderStreamOptions::default();
    options.stream.request.signal = Some(parent.signal());
    let first = call(&gate.stream, "test", options);
    let events = first.events();
    drop(first);
    let parked = gate.requests.recv().await.unwrap();
    let next = gate.call();
    drop(events);
    parked.signal.cancelled().await;
    let admitted = gate.requests.recv().await.unwrap();
    assert!(
      !parent.signal().aborted(),
      "consumer loss must not abort its caller"
    );
    assert!(!admitted.signal.aborted());
    admitted.finish();
    assert_eq!(next.result().await.stop_reason, StopReason::Stop);
    gate.state(None).await;
    assert!(
      gate.requests.try_recv().is_err(),
      "each request is sent only once"
    );
  })
  .await
  .expect("dropping a parked consumer releases the only provider permit");
}

#[tokio::test]
async fn dropping_one_handle_preserves_other_handles_and_event_consumers() {
  tokio::time::timeout(Duration::from_secs(1), async {
    let mut gate = ParkedGate::new(true);
    let first = gate.call();
    let handle = first.clone();
    let mut events = first.events();
    let parked = gate.requests.recv().await.unwrap();
    drop(first);
    parked.finish();
    assert_eq!(handle.result().await.stop_reason, StopReason::Stop);
    drop(handle);
    assert!(matches!(
      events.next().await,
      Some(AssistantMessageEvent::Done { .. })
    ));
    assert!(events.next().await.is_none());
    gate.state(None).await;
    assert!(gate.requests.try_recv().is_err());
  })
  .await
  .expect("remaining handles receive their terminal result and event");
}

#[tokio::test]
async fn into_result_retains_admission_until_its_terminal_result() {
  tokio::time::timeout(Duration::from_secs(1), async {
    let mut gate = ParkedGate::new(true);
    let mut result = Box::pin(gate.call().into_result());
    assert!((&mut result).now_or_never().is_none());
    let parked = gate.requests.recv().await.unwrap();
    let next = gate.call();
    parked.finish();
    assert_eq!(result.await.stop_reason, StopReason::Stop);
    let admitted = gate.requests.recv().await.unwrap();
    assert!(!admitted.signal.aborted());
    admitted.finish();
    assert_eq!(next.into_result().await.stop_reason, StopReason::Stop);
    gate.state(None).await;
    assert!(gate.requests.try_recv().is_err());
  })
  .await
  .expect("result-only consumers complete without early cancellation or replay");
}

#[tokio::test]
async fn dropping_a_queued_consumer_cancels_acquisition_without_sending() {
  tokio::time::timeout(Duration::from_secs(1), async {
    let mut gate = ParkedGate::new(true);
    let held = gate
      .admission
      .acquire(AdmissionRequest {
        provider_id: "test".to_owned(),
        priority: AdmissionPriority::Interactive,
        on_queued: QueuedNotice::new(|| {}),
      })
      .await
      .unwrap();
    let waiting = gate.call();
    gate.state(Some(ModelAdmission::Queued)).await;
    drop(waiting);
    gate.state(None).await;
    assert!(gate.requests.try_recv().is_err());
    drop(held);
    let next = gate.call();
    let admitted = gate.requests.recv().await.unwrap();
    assert!(
      !admitted.signal.aborted(),
      "only the surviving request is sent"
    );
    admitted.finish();
    assert_eq!(next.into_result().await.stop_reason, StopReason::Stop);
    gate.state(None).await;
    assert!(gate.requests.try_recv().is_err());
  })
  .await
  .expect("a dropped queued request releases its acquisition and tracker");
}

#[tokio::test]
async fn upstream_abort_stops_parked_limited_and_unlimited_streams() {
  tokio::time::timeout(Duration::from_secs(1), async {
    for limited in [true, false] {
      let mut gate = ParkedGate::new(limited);
      let parent = AbortController::new();
      let mut options = ProviderStreamOptions::default();
      options.stream.request.signal = Some(parent.signal());
      let stream = call(&gate.stream, "test", options);
      let parked = gate.requests.recv().await.unwrap();
      parent.abort(None);
      assert_eq!(stream.result().await.stop_reason, StopReason::Aborted);
      assert!(parked.signal.aborted());
      gate.state(None).await;
      let next = gate.call();
      let admitted = gate.requests.recv().await.unwrap();
      admitted.finish();
      assert_eq!(next.into_result().await.stop_reason, StopReason::Stop);
      gate.state(None).await;
      assert!(gate.requests.try_recv().is_err());
    }
  })
  .await
  .expect("caller cancellation propagates during forwarding, not just acquisition");
}

#[tokio::test]
async fn dropping_an_unlimited_consumer_releases_its_background_exclusion() {
  tokio::time::timeout(Duration::from_secs(1), async {
    let mut gate = ParkedGate::new(false);
    let stream = gate.call();
    let parked = gate.requests.recv().await.unwrap();
    gate.state(Some(ModelAdmission::Generating)).await;
    drop(stream);
    parked.signal.cancelled().await;
    gate.state(None).await;
    let background = gate
      .admission
      .acquire(AdmissionRequest {
        provider_id: "test".to_owned(),
        priority: AdmissionPriority::Background,
        on_queued: QueuedNotice::new(|| {}),
      })
      .await
      .unwrap();
    drop(background);
    assert!(gate.requests.try_recv().is_err());
  })
  .await
  .expect("an abandoned unlimited response releases its slot or pending acquire");
}

#[derive(Default)]
struct ReportingAdmission {
  preempted: CancellationToken,
  reports: Arc<Mutex<Vec<AdmissionFeedback>>>,
}

impl ProviderAdmission for ReportingAdmission {
  fn acquire(
    &self,
    request: AdmissionRequest,
  ) -> impl Future<Output = Result<ModelPermit, AdmissionError>> + Send {
    assert_eq!(request.priority, AdmissionPriority::Interactive);
    let reports = Arc::clone(&self.reports);
    std::future::ready(Ok(ModelPermit::reporting_feedback(
      self.preempted.clone(),
      move |feedback| reports.lock().unwrap().push(feedback),
    )))
  }
}

fn reporting_gate() -> (Arc<ReportingAdmission>, ParkedGate) {
  let (settings, dir) = settings(&serde_json::json!({ "providerMaxInFlight": { "test": 1 } }));
  let recorder = Arc::new(ReportingAdmission::default());
  let admission = AdmissionHandle::new(Arc::clone(&recorder));
  (
    recorder,
    ParkedGate::with_admission(settings, dir, admission),
  )
}

impl ParkedRequest {
  fn rate_limit(&self) {
    let mut error = super::failure(&model("test"), StopReason::Error, "limited".into());
    error.diagnostics = Some(vec![AssistantMessageDiagnostic {
      kind: DiagnosticKind::ProviderStreamFailure,
      error: None,
      details: serde_json::json!({ "status": 429, "retryAfterMs": 2_500 })
        .as_object()
        .cloned(),
    }]);
    self.sink.push(AssistantMessageEvent::Error {
      reason: ErrorReason::Error,
      error,
    });
  }
}

#[tokio::test]
async fn terminal_events_and_result_only_streams_report_each_outcome_once() {
  let (recorder, mut gate) = reporting_gate();
  let success = gate.call();
  gate.requests.recv().await.unwrap().finish();
  assert_eq!(success.into_result().await.stop_reason, StopReason::Stop);
  let limited = gate.call();
  gate.requests.recv().await.unwrap().rate_limit();
  assert_eq!(limited.into_result().await.stop_reason, StopReason::Error);
  let rejected = gate.call();
  let request = gate.requests.recv().await.unwrap();
  request.sink.end(Some(super::failure(
    &model("test"),
    StopReason::Error,
    "rejected".into(),
  )));
  assert_eq!(rejected.into_result().await.stop_reason, StopReason::Error);
  gate.state(None).await;
  assert_eq!(
    *recorder.reports.lock().unwrap(),
    [
      AdmissionOutcome::Success.into(),
      AdmissionFeedback {
        outcome: AdmissionOutcome::RateLimited,
        retry_after_ms: Some(2_500),
      },
      AdmissionOutcome::Rejected.into(),
    ]
  );
}

#[tokio::test(start_paused = true)]
async fn retry_after_delays_the_next_provider_start_until_success_resets_pacing() {
  let mut gate = ParkedGate::new(true);
  let first = gate.call();
  gate.requests.recv().await.unwrap().rate_limit();
  assert_eq!(first.into_result().await.stop_reason, StopReason::Error);
  let start = tokio::time::Instant::now();
  let second = gate.call();
  let admitted = gate.requests.recv().await.unwrap();
  assert_eq!(start.elapsed(), Duration::from_millis(2_500));
  admitted.finish();
  assert_eq!(second.into_result().await.stop_reason, StopReason::Stop);
  let third = gate.call();
  gate.requests.recv().await.unwrap().finish();
  assert_eq!(start.elapsed(), Duration::from_millis(2_500));
  assert_eq!(third.into_result().await.stop_reason, StopReason::Stop);
}

#[tokio::test]
async fn interrupted_streams_cancel_the_provider_and_release_each_permit_once() {
  let (recorder, mut gate) = reporting_gate();
  let dropped = gate.call();
  let request = gate.requests.recv().await.unwrap();
  drop(dropped);
  gate.state(None).await;
  assert!(request.signal.aborted());

  let closed = gate.call();
  gate.requests.recv().await.unwrap().sink.end(None);
  gate.state(None).await;
  assert_eq!(
    closed.into_result().now_or_never().unwrap().stop_reason,
    StopReason::Aborted
  );

  let controller = AbortController::new();
  let mut options = ProviderStreamOptions::default();
  options.stream.request.signal = Some(controller.signal());
  let cancelled = call(&gate.stream, "test", options);
  let request = gate.requests.recv().await.unwrap();
  controller.abort(None);
  request.finish();
  assert_eq!(
    cancelled.into_result().await.stop_reason,
    StopReason::Aborted
  );

  let preempted = gate.call();
  let request = gate.requests.recv().await.unwrap();
  recorder.preempted.cancel();
  request.rate_limit();
  assert_eq!(
    preempted.into_result().await.stop_reason,
    StopReason::Aborted
  );
  gate.state(None).await;
  assert!(request.signal.aborted());

  let before_start = gate.call();
  assert_eq!(
    before_start.into_result().await.stop_reason,
    StopReason::Aborted
  );
  gate.state(None).await;
  assert!(gate.requests.try_recv().is_err());
  assert_eq!(
    *recorder.reports.lock().unwrap(),
    [AdmissionFeedback::from(AdmissionOutcome::Cancelled); 5]
  );
}
