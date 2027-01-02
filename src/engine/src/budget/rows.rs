use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use eukhe_ai::api::{
  CancelDeferredFn, ClassifyFn, FetchDeferredFn, GenerateImagesFn, StreamFn, StreamSimpleFn,
};
use eukhe_ai::models::{Models, Provider};
use eukhe_ai::quirks::cache_write_1h_multiplier;
use eukhe_ai::utils::context_tokens::model_tokenizer;
use eukhe_ai::utils::event_stream::{AssistantMessageEventStream, StreamCancellation};
use eukhe_budget::{actual_spend, worst_case_cost_micros, RequestBound, Use, REQUEST_MIN_MS};
use eukhe_types::budget::{BudgetAmounts, BUDGET_AMOUNT_MAX};
use eukhe_types::pi_ai::{
  AssistantImages, AssistantMessageEvent, ClassifierResult, ClassifierStopReason, DoneReason,
  ImagesStopReason, IndexMap, Model, Partial, TranscriptContext, Usage,
};
use futures::{FutureExt as _, StreamExt as _};

use super::gate::{
  deferred_key, failed_spend, terminal_event, GatedOptions, Request, Row, DEFAULT_DEADLINE_MS,
};
use super::notices;
use super::{Admission, BudgetGate};
use crate::execution::rlm::now_millis;

const CLASSIFY_OUTPUT_CAP: u64 = 1024;

fn gated<O: GatedOptions>(
  gate: &Arc<BudgetGate>,
  inner: &Row<O>,
  model: &Model,
  context: &TranscriptContext,
  options: O,
) -> AssistantMessageEventStream {
  if !gate.fills_runs() && !gate.ledger.exists() {
    return inner(model, context, options);
  }
  gate.saw(super::runs::SeenModel::from(model));
  let outer = AssistantMessageEventStream::new();
  let request = Request {
    gate: Arc::clone(gate),
    model: model.clone(),
    inner: Arc::clone(inner),
    sink: outer.downgrade(),
  };
  tokio::spawn(request.run(context.clone(), options));
  outer
}

pub(crate) fn gate_provider(gate: &Arc<BudgetGate>, mut provider: Provider) -> Provider {
  let stream: StreamFn = {
    let gate = Arc::clone(gate);
    let inner = provider.stream;
    Arc::new(move |model, context, options| gated(&gate, &inner, model, context, options))
  };
  let stream_simple: StreamSimpleFn = {
    let gate = Arc::clone(gate);
    let inner = provider.stream_simple;
    Arc::new(move |model, context, options| gated(&gate, &inner, model, context, options))
  };
  provider.stream = stream;
  provider.stream_simple = stream_simple;
  provider.fetch_deferred = provider
    .fetch_deferred
    .map(|inner| gate_fetch_deferred(Arc::clone(gate), inner));
  provider.cancel_deferred = provider
    .cancel_deferred
    .map(|inner| gate_cancel_deferred(Arc::clone(gate), inner));
  provider.classify = provider
    .classify
    .map(|inner| gate_classify(Arc::clone(gate), inner));
  provider.generate_images = provider
    .generate_images
    .map(|inner| gate_generate_images(Arc::clone(gate), inner));
  provider
}

pub fn wrap_models_with_budget(models: &Models, gate: &Arc<BudgetGate>) {
  for provider in models.get_providers() {
    models.set_provider(gate_provider(gate, (*provider).clone()));
  }
  let gate = Arc::clone(gate);
  models.layer_new_providers(Arc::new(move |provider| gate_provider(&gate, provider)));
}

fn gate_fetch_deferred(gate: Arc<BudgetGate>, inner: FetchDeferredFn) -> FetchDeferredFn {
  Arc::new(move |model, handle, mut options| {
    let key = deferred_key(handle);
    let Some(held) = gate.take_deferred(&key) else {
      return inner(model, handle, options);
    };
    let outer = AssistantMessageEventStream::new();
    let sink = outer.downgrade();
    let cancellation = StreamCancellation::new(options.request.signal.take());
    options.request.signal = Some(cancellation.signal().clone());
    let response = inner(model, handle, options);
    let mut events = response.events();
    let gate = Arc::clone(&gate);
    let model = model.clone();
    tokio::spawn(async move {
      let mut started: Option<Partial> = None;
      let (spend, last) = loop {
        let event = tokio::select! {
          biased;
          () = sink.closed() => {
            cancellation.cancel();
            break (None, None);
          }
          event = events.next() => event,
        };
        let Some(event) = event.or_else(|| response.result().now_or_never().map(terminal_event))
        else {
          break (None, None);
        };
        match event {
          AssistantMessageEvent::Done { reason, message } => match reason {
            DoneReason::Deferred => {
              gate.park_deferred(key, held);
              sink.push(AssistantMessageEvent::Done { reason, message });
              return;
            }
            DoneReason::Stop | DoneReason::Length | DoneReason::ToolUse => {
              break (
                Some(actual_spend(&message.usage)),
                Some(AssistantMessageEvent::Done { reason, message }),
              );
            }
          },
          AssistantMessageEvent::Error { .. } => break (None, Some(event)),
          AssistantMessageEvent::Start { partial } => {
            started = Some(partial.clone());
            sink.push(AssistantMessageEvent::Start { partial });
          }
          AssistantMessageEvent::PromptProgress { .. }
          | AssistantMessageEvent::TextStart { .. }
          | AssistantMessageEvent::TextDelta { .. }
          | AssistantMessageEvent::TextEnd { .. }
          | AssistantMessageEvent::ThinkingStart { .. }
          | AssistantMessageEvent::ThinkingDelta { .. }
          | AssistantMessageEvent::ThinkingEnd { .. }
          | AssistantMessageEvent::ToolCallStart { .. }
          | AssistantMessageEvent::ToolCallDelta { .. }
          | AssistantMessageEvent::ToolCallEnd { .. } => sink.push(event),
        }
      };
      drop(events);
      drop(response);
      let spend = spend.unwrap_or_else(|| {
        let error = last
          .as_ref()
          .and_then(AssistantMessageEvent::terminal_message);
        let snapshot = started.map(|partial| partial.snapshot());
        let Some(streamed) = snapshot.as_ref().or(error) else {
          return held.full();
        };
        failed_spend(
          &model.cost,
          &model_tokenizer(&model),
          &error.unwrap_or(streamed).usage,
          streamed,
          held.full(),
        )
      });
      held.settle(spend).await;
      if let Some(last) = last {
        sink.push(last);
      }
      sink.end(None);
    });
    outer
  })
}

fn gate_cancel_deferred(gate: Arc<BudgetGate>, inner: CancelDeferredFn) -> CancelDeferredFn {
  Arc::new(move |model, handle, options| {
    let held = gate.take_deferred(&deferred_key(handle));
    let cancelled = inner(model, handle, options);
    async move {
      let result = cancelled.await;
      if let Some(held) = held {
        let full = held.full();
        held.settle(full).await;
      }
      result
    }
    .boxed()
  })
}

async fn run_other<T, F: Future<Output = T>>(
  gate: &Arc<BudgetGate>,
  label: String,
  bound: BudgetAmounts,
  dispatch: impl FnOnce() -> F,
  usage: impl FnOnce(&T) -> Option<&Usage>,
  refused: impl FnOnce(String) -> T,
) -> T {
  let reserved = gate
    .reserve(
      Use::Side,
      label,
      None,
      gate.keep(),
      vec![BudgetAmounts {
        time_ms: DEFAULT_DEADLINE_MS,
        requests: 0,
        ..bound
      }],
      REQUEST_MIN_MS,
    )
    .await;
  let (held, report) = match reserved {
    Ok(Admission::Pass) => return dispatch().await,
    Err(error) => return refused(notices::ledger_failed("the request was not sent", &error)),
    Ok(Admission::Refused { short, .. }) => return refused(notices::request_refused(short)),
    Ok(Admission::Granted { held, report, .. }) => (held, report),
  };
  let call = dispatch();
  let result = if report.deadline_ms.is_some() {
    let after = Duration::from_millis(held.reservation.amount.time_ms);
    let Ok(result) = tokio::time::timeout(after, call).await else {
      let full = held.full();
      held.settle(full).await;
      return refused(notices::REQUEST_STOPPED.to_owned());
    };
    result
  } else {
    call.await
  };
  let spend = usage(&result).map_or_else(|| held.full(), actual_spend);
  held.settle(spend).await;
  result
}

fn gate_classify(gate: Arc<BudgetGate>, inner: ClassifyFn) -> ClassifyFn {
  Arc::new(move |model, context, options| {
    if !gate.ledger.exists() {
      return inner(model, context, options);
    }
    let gate = Arc::clone(&gate);
    let inner = Arc::clone(&inner);
    let model = model.clone();
    let context = context.clone();
    async move {
      let bound = BudgetAmounts {
        cost_micros: worst_case_cost_micros(
          &model.cost,
          RequestBound {
            input_tokens: model.context_window,
            billed_input_tokens: model.context_window,
            output_cap: CLASSIFY_OUTPUT_CAP,
            price_multiplier: 1.0,
            cache_write_1h_multiplier: cache_write_1h_multiplier(&model.id),
          },
        ),
        tokens: model.context_window.saturating_add(CLASSIFY_OUTPUT_CAP),
        ..BudgetAmounts::default()
      };
      let refused = |text: String| ClassifierResult {
        api: model.api.clone(),
        provider: model.provider.clone(),
        model: model.id.clone(),
        answers: IndexMap::new(),
        usage: None,
        stop_reason: ClassifierStopReason::Error,
        error_message: Some(text),
        timestamp: now_millis(),
      };
      let label = format!("classify:{}/{}", model.provider, model.id);
      run_other(
        &gate,
        label,
        bound,
        || inner(&model, &context, options),
        |result| result.usage.as_ref(),
        refused,
      )
      .await
    }
    .boxed()
  })
}

fn gate_generate_images(gate: Arc<BudgetGate>, inner: GenerateImagesFn) -> GenerateImagesFn {
  Arc::new(move |model, context, options| {
    if !gate.ledger.exists() {
      return inner(model, context, options);
    }
    let gate = Arc::clone(&gate);
    let inner = Arc::clone(&inner);
    let model = model.clone();
    let context = context.clone();
    async move {
      let bound = BudgetAmounts {
        cost_micros: BUDGET_AMOUNT_MAX,
        tokens: BUDGET_AMOUNT_MAX,
        ..BudgetAmounts::default()
      };
      let refused = |text: String| AssistantImages {
        api: model.api.clone(),
        provider: model.provider.clone(),
        model: model.id.clone(),
        output: Vec::new(),
        response_id: None,
        usage: None,
        stop_reason: ImagesStopReason::Error,
        error_message: Some(text),
        timestamp: now_millis(),
      };
      let label = format!("images:{}/{}", model.provider, model.id);
      run_other(
        &gate,
        label,
        bound,
        || inner(&model, &context, options),
        |result| result.usage.as_ref(),
        refused,
      )
      .await
    }
    .boxed()
  })
}
