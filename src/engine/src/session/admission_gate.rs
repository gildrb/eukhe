use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_ai::api::{StreamFn, StreamSimpleFn};
use eukhe_ai::models::{Models, Provider};
use eukhe_ai::utils::event_stream::{
  AssistantMessageEventStream, StreamCancellation, WeakAssistantMessageEventStream,
};
use eukhe_ai::utils::stream_idle::StreamClock;
use eukhe_types::daemon::agent_roster::ModelAdmission;
use eukhe_types::pi_ai::{
  AssistantMessage, AssistantMessageDiagnostic, AssistantMessageEvent, DiagnosticKind, ErrorReason,
  Model, StopReason, TranscriptContext, Usage,
};
use futures::{FutureExt as _, StreamExt as _};

use crate::budget::{gate_provider, BudgetGate};
use crate::session::admission::{
  AdmissionError, AdmissionHandle, QueuedNotice, ADMISSION_CAPACITY_DIAGNOSTIC,
};
use crate::session::settings::EukheSettings;

pub type AdmissionStateSink = Arc<dyn Fn(Option<ModelAdmission>) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
  Asking,
  Queued,
  Generating,
}

struct Tracker {
  requests: Mutex<TrackerState>,
  sink: Option<AdmissionStateSink>,
  next_id: AtomicU64,
}

#[derive(Default)]
struct TrackerState {
  phases: HashMap<u64, Phase>,
  reported: Option<ModelAdmission>,
}

impl Tracker {
  fn set(&self, id: u64, phase: Option<Phase>) {
    let mut state = self.requests.lock().unwrap_or_else(PoisonError::into_inner);
    if phase == Some(Phase::Queued) && state.phases.get(&id) != Some(&Phase::Asking) {
      return;
    }
    match phase {
      Some(phase) => {
        state.phases.insert(id, phase);
      }
      None => {
        state.phases.remove(&id);
      }
    }
    let phases = || state.phases.values();
    let current = if phases().any(|phase| *phase == Phase::Generating) {
      Some(ModelAdmission::Generating)
    } else if phases().any(|phase| *phase == Phase::Queued) {
      Some(ModelAdmission::Queued)
    } else {
      None
    };
    if current == state.reported {
      return;
    }
    state.reported = current;
    if let Some(sink) = &self.sink {
      sink(current);
    }
  }
}

struct Tracked {
  tracker: Arc<Tracker>,
  id: u64,
}

impl Tracked {
  fn new(tracker: &Arc<Tracker>) -> Self {
    let id = tracker.next_id.fetch_add(1, Ordering::Relaxed);
    tracker.set(id, Some(Phase::Asking));
    Self {
      tracker: Arc::clone(tracker),
      id,
    }
  }

  fn queued_notice(&self) -> QueuedNotice {
    let tracker = Arc::clone(&self.tracker);
    let id = self.id;
    QueuedNotice::new(move || tracker.set(id, Some(Phase::Queued)))
  }

  fn generating(&self) {
    self.tracker.set(self.id, Some(Phase::Generating));
  }
}

impl Drop for Tracked {
  fn drop(&mut self) {
    self.tracker.set(self.id, None);
  }
}

fn abort_stream(sink: &WeakAssistantMessageEventStream, model: &Model) {
  if let Some(sink) = sink.upgrade() {
    sink.push(AssistantMessageEvent::Error {
      reason: ErrorReason::Aborted,
      error: failure(model, StopReason::Aborted, "Request was aborted".to_owned()),
    });
    sink.end(None);
  }
}

async fn forward(
  inner: AssistantMessageEventStream,
  sink: &WeakAssistantMessageEventStream,
  cancellation: &StreamCancellation,
  model: &Model,
) {
  let mut events = inner.events();
  let closed = sink.closed();
  let aborted = cancellation.signal().cancelled();
  tokio::pin!(closed, aborted);
  loop {
    let event = tokio::select! {
      biased;
      () = &mut closed => return,
      _ = &mut aborted => {
        abort_stream(sink, model);
        return;
      }
      event = events.next() => event,
    };
    let Some(sink) = sink.upgrade() else {
      return;
    };
    if let Some(event) = event {
      sink.push(event);
    } else {
      sink.end(inner.result().now_or_never());
      return;
    }
  }
}

pub(crate) struct AdmissionGate {
  admission: AdmissionHandle,
  settings: Arc<EukheSettings>,
  tracker: Arc<Tracker>,
}

impl AdmissionGate {
  pub(crate) fn new(
    admission: AdmissionHandle,
    settings: Arc<EukheSettings>,
    sink: Option<AdmissionStateSink>,
  ) -> Arc<Self> {
    Arc::new(Self {
      admission,
      settings,
      tracker: Arc::new(Tracker {
        requests: Mutex::new(TrackerState::default()),
        sink,
        next_id: AtomicU64::new(0),
      }),
    })
  }

  fn admitted(
    self: &Arc<Self>,
    provider_id: &str,
    model: &Model,
    context: &TranscriptContext,
    cancellation: StreamCancellation,
    clock: Option<StreamClock>,
    start: impl FnOnce(&Model, &TranscriptContext) -> AssistantMessageEventStream + Send + 'static,
  ) -> AssistantMessageEventStream {
    let outer = AssistantMessageEventStream::new();
    let sink = outer.downgrade();
    let gate = Arc::clone(self);
    let provider_id = provider_id.to_owned();
    let model = model.clone();
    let context = context.clone();
    tokio::spawn(async move {
      let tracked = Tracked::new(&gate.tracker);
      let queued = clock.as_ref().map(StreamClock::hold);
      let limits = gate.settings.manager().get_admission_limits();
      let acquire = gate
        .admission
        .interactive(provider_id, tracked.queued_notice(), &limits);
      let acquired = tokio::select! {
        biased;
        () = sink.closed() => return,
        _ = cancellation.signal().cancelled() => None,
        acquired = acquire => Some(acquired),
      };
      drop(queued);
      let permit = match acquired {
        None => {
          abort_stream(&sink, &model);
          return;
        }
        Some(Err(error)) => {
          if let Some(sink) = sink.upgrade() {
            let mut message = failure(&model, StopReason::Error, error.to_string());
            if matches!(error, AdmissionError::QueueFull(_)) {
              message.diagnostics = Some(vec![AssistantMessageDiagnostic {
                kind: DiagnosticKind::parse(ADMISSION_CAPACITY_DIAGNOSTIC),
                error: None,
                details: None,
              }]);
            }
            sink.push(AssistantMessageEvent::Error {
              reason: ErrorReason::Error,
              error: message,
            });
            sink.end(None);
          }
          return;
        }
        Some(Ok(permit)) => permit,
      };
      tracked.generating();
      if sink.is_closed() {
        return;
      }
      if cancellation.signal().aborted() {
        abort_stream(&sink, &model);
        return;
      }
      let inner = start(&model, &context);
      forward(inner, &sink, &cancellation, &model).await;
      drop(cancellation);
      drop(permit);
      drop(tracked);
    });
    outer
  }
}

fn failure(model: &Model, stop_reason: StopReason, error_message: String) -> AssistantMessage {
  let timestamp = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |elapsed| {
      u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
    });
  AssistantMessage {
    content: Vec::new(),
    api: model.api.clone(),
    provider: model.provider.clone(),
    model: model.id.clone(),
    response_model: None,
    response_id: None,
    provider_thinking_level: None,
    thinking_level: None,
    diagnostics: None,
    usage: Usage::default(),
    stop_reason,
    deferred: None,
    error_message: Some(error_message),
    raw_stop_reason: None,
    end_turn: None,
    timestamp,
    duration_ms: None,
    timing: None,
  }
}

pub(crate) fn wrap_models_with_admission(
  models: &Models,
  gate: &Arc<AdmissionGate>,
  budget: &Arc<BudgetGate>,
) {
  let gate = Arc::clone(gate);
  let budget = Arc::clone(budget);
  let layer = move |provider: Provider| {
    let mut provider = gate_provider(&budget, provider);
    provider.stream = gate_stream_fn(Arc::clone(&gate), provider.id.clone(), provider.stream);
    provider.stream_simple = gate_stream_simple_fn(
      Arc::clone(&gate),
      provider.id.clone(),
      provider.stream_simple,
    );
    provider
  };
  for provider in models.get_providers() {
    models.set_provider(layer((*provider).clone()));
  }
  models.layer_new_providers(Arc::new(layer));
}

fn gate_stream_fn(gate: Arc<AdmissionGate>, provider_id: String, inner: StreamFn) -> StreamFn {
  Arc::new(move |model, context, mut options| {
    let cancellation = StreamCancellation::new(options.stream.request.signal.take());
    options.stream.request.signal = Some(cancellation.signal().clone());
    let clock = options.stream.request.stream_clock.clone();
    let inner = Arc::clone(&inner);
    gate.admitted(
      &provider_id,
      model,
      context,
      cancellation,
      clock,
      move |model, context| inner(model, context, options),
    )
  })
}

fn gate_stream_simple_fn(
  gate: Arc<AdmissionGate>,
  provider_id: String,
  inner: StreamSimpleFn,
) -> StreamSimpleFn {
  Arc::new(move |model, context, mut options| {
    let cancellation = StreamCancellation::new(options.stream.request.signal.take());
    options.stream.request.signal = Some(cancellation.signal().clone());
    let clock = options.stream.request.stream_clock.clone();
    let inner = Arc::clone(&inner);
    gate.admitted(
      &provider_id,
      model,
      context,
      cancellation,
      clock,
      move |model, context| inner(model, context, options),
    )
  })
}

#[cfg(test)]
mod tests;
