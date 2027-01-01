use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use eukhe_ai::api::simple_options::thinking_budget_for_level;
use eukhe_ai::quirks::{cache_write_1h_multiplier, service_tier_multiplier};
use eukhe_ai::types::{ProviderStreamOptions, SimpleStreamOptions, StreamOptions};
use eukhe_ai::utils::context_tokens::{context_tokens, message_tokens, model_tokenizer};
use eukhe_ai::utils::event_stream::{
  AssistantMessageEventStream, StreamCancellation, WeakAssistantMessageEventStream,
};
use eukhe_ai::utils::retry::BUDGET_REFUSAL_DIAGNOSTIC;
use eukhe_budget::{
  actual_spend, worst_case_cost_micros, RequestBound, Use, FINAL_MIN_MS, REQUEST_MIN_MS,
};
use eukhe_chord::context::AbortSignal;
use eukhe_durable::harness::generation::IDEMPOTENCY_KEY_HEADER;
use eukhe_tokens::Tokenizer;
use eukhe_types::budget::{BudgetAmounts, BudgetDimension, BudgetLimits, BudgetReport};
use eukhe_types::pi_ai::{
  AssistantContentBlock, AssistantMessage, AssistantMessageDiagnostic, AssistantMessageEvent,
  DeferredHandle, DiagnosticKind, DoneReason, ErrorReason, JsonValue, Message, Model, ModelCost,
  Partial, ServiceTier, StopReason, ToolChoice, TranscriptContext, Usage, UserContent, UserMessage,
};
use futures::{FutureExt as _, StreamExt as _};

use super::notices::{self, NoticeKind};
use super::runs::{Checked, SeenModel};
use super::{Admission, BudgetGate, Held};
use crate::execution::rlm::now_millis;

pub(super) const FRAMING_TOKENS: u64 = 16;
const MIN_CAP: u64 = 1024;
const TOOL_RESERVE: u64 = 4096;
const FINAL_CAP: u64 = 2048;
const FINAL_MIN_CAP: u64 = 256;
const FINAL_TIME_MS: u64 = 120_000;
const FINAL_MIN_TIME_MS: u64 = 20_000;
pub(super) const DEFAULT_DEADLINE_MS: u64 = 600_000;

fn final_time_ms(budget_ms: Option<u64>, longest_ms: Option<u64>) -> u64 {
  let quarter = budget_ms.map_or(FINAL_TIME_MS, |budget| budget / 4);
  let twice = longest_ms.map_or(FINAL_TIME_MS, |longest| longest.saturating_mul(2));
  let kept = FINAL_TIME_MS.min(quarter).min(twice).max(FINAL_MIN_TIME_MS);
  budget_ms.map_or(kept, |budget| kept.min(budget / 2))
}

#[derive(Debug, Clone, Copy)]
pub(super) struct CostFacts<'a> {
  pub cost: &'a ModelCost,
  pub price_multiplier: f64,
  pub cache_write_1h_multiplier: Option<f64>,
  pub output_extra: u64,
  pub max_output: u64,
  pub final_ms: u64,
}

impl CostFacts<'_> {
  pub(super) fn amount(&self, input: u64, cap: u64, time_ms: u64) -> BudgetAmounts {
    let output = cap.saturating_add(self.output_extra).min(self.max_output);
    BudgetAmounts {
      cost_micros: worst_case_cost_micros(
        self.cost,
        RequestBound {
          input_tokens: input,
          billed_input_tokens: input,
          output_cap: output,
          price_multiplier: self.price_multiplier,
          cache_write_1h_multiplier: self.cache_write_1h_multiplier,
        },
      ),
      tokens: input.saturating_add(output),
      time_ms,
      tool_calls: 0,
      requests: 1,
    }
  }

  pub(super) fn final_need(&self, input: u64, cap: u64) -> BudgetAmounts {
    let response = cap.saturating_add(self.output_extra).min(self.max_output);
    self.amount(
      input.saturating_add(response).saturating_add(TOOL_RESERVE),
      FINAL_CAP,
      self.final_ms,
    )
  }
}

pub(super) fn least_first(
  limits: &BudgetLimits,
  longest_ms: Option<u64>,
) -> (BudgetAmounts, BudgetAmounts) {
  let facts = CostFacts {
    cost: &ModelCost::default(),
    price_multiplier: 1.0,
    cache_write_1h_multiplier: None,
    output_extra: 0,
    max_output: u64::MAX,
    final_ms: final_time_ms(limits.time_ms, longest_ms),
  };
  (
    facts.amount(0, MIN_CAP, DEFAULT_DEADLINE_MS),
    facts.final_need(0, MIN_CAP),
  )
}

pub(super) fn prompt_tokens(tokenizer: &Tokenizer, messages: &[Message]) -> u64 {
  let counted = context_tokens(tokenizer, messages);
  let local = messages.len() - counted.last_usage_index.map_or(0, |index| index + 1);
  counted
    .tokens
    .saturating_add(FRAMING_TOKENS.saturating_mul(local as u64))
}

pub(super) fn offers(
  facts: &CostFacts<'_>,
  input: u64,
  want_cap: u64,
  deadline_ms: u64,
) -> (BudgetAmounts, Vec<u64>, Vec<BudgetAmounts>) {
  let mut caps = vec![want_cap];
  let mut smallest = want_cap;
  while smallest > MIN_CAP {
    smallest = (smallest / 2).max(MIN_CAP);
    caps.push(smallest);
  }
  let keep = facts.final_need(input, smallest);
  let amounts = caps
    .iter()
    .map(|cap| facts.amount(input, *cap, deadline_ms))
    .collect();
  (keep, caps, amounts)
}

pub(super) fn failed_spend(
  cost: &ModelCost,
  tokenizer: &Tokenizer,
  reported: &Usage,
  streamed: &AssistantMessage,
  full: BudgetAmounts,
) -> BudgetAmounts {
  let nothing = reported.input == 0
    && reported.output == 0
    && reported.cache_read == 0
    && reported.cache_write == 0
    && reported.cost.total <= 0.0;
  if nothing {
    return BudgetAmounts {
      requests: 1,
      ..full
    };
  }
  let counted = message_tokens(tokenizer, &Message::Assistant(streamed.clone()));
  let missing = counted.saturating_sub(reported.output);
  let spend = actual_spend(reported);
  if missing == 0 {
    return spend;
  }
  BudgetAmounts {
    cost_micros: spend.cost_micros.saturating_add(worst_case_cost_micros(
      cost,
      RequestBound {
        input_tokens: 0,
        billed_input_tokens: full.tokens,
        output_cap: missing,
        price_multiplier: 1.0,
        cache_write_1h_multiplier: None,
      },
    )),
    tokens: spend.tokens.saturating_add(missing),
    ..spend
  }
}

pub(super) fn deferred_key(handle: &DeferredHandle) -> String {
  format!("{}/{}", handle.provider, handle.id)
}

fn declares_tools(context: &TranscriptContext) -> bool {
  context.messages().iter().any(|message| {
    message.as_system().is_some_and(|system| {
      system
        .tools_added
        .as_ref()
        .is_some_and(|tools| !tools.is_empty())
    })
  })
}

pub(super) trait GatedOptions: Clone + Send + 'static {
  fn stream(&self) -> &StreamOptions;
  fn stream_mut(&mut self) -> &mut StreamOptions;
  fn service_tier(&self) -> Option<&str>;
  fn output_extra(&self, model: &Model) -> u64;
  fn disable_tools(&mut self);
}

impl GatedOptions for SimpleStreamOptions {
  fn stream(&self) -> &StreamOptions {
    &self.stream
  }

  fn stream_mut(&mut self) -> &mut StreamOptions {
    &mut self.stream
  }

  fn service_tier(&self) -> Option<&str> {
    self.stream.service_tier.map(ServiceTier::as_str)
  }

  fn output_extra(&self, model: &Model) -> u64 {
    self
      .reasoning
      .filter(|_| model.reasoning)
      .map_or(0, |level| {
        thinking_budget_for_level(level, self.thinking_budgets.as_ref())
      })
  }

  fn disable_tools(&mut self) {
    self.tool_choice = Some(ToolChoice::None);
  }
}

impl GatedOptions for ProviderStreamOptions {
  fn stream(&self) -> &StreamOptions {
    &self.stream
  }

  fn stream_mut(&mut self) -> &mut StreamOptions {
    &mut self.stream
  }

  fn service_tier(&self) -> Option<&str> {
    self
      .extra
      .get("serviceTier")
      .and_then(JsonValue::as_str)
      .or_else(|| self.stream.service_tier.map(ServiceTier::as_str))
  }

  fn output_extra(&self, _model: &Model) -> u64 {
    0
  }

  fn disable_tools(&mut self) {
    self
      .extra
      .insert("toolChoice".to_owned(), JsonValue::from("none"));
  }
}

fn request_key(options: &impl GatedOptions) -> Option<String> {
  options
    .stream()
    .request
    .headers
    .as_ref()?
    .iter()
    .find(|(name, _)| name.eq_ignore_ascii_case(IDEMPOTENCY_KEY_HEADER))
    .and_then(|(_, value)| value.clone())
}

pub(super) type Row<O> =
  Arc<dyn Fn(&Model, &TranscriptContext, O) -> AssistantMessageEventStream + Send + Sync>;

impl From<&Model> for SeenModel {
  fn from(model: &Model) -> Self {
    Self {
      provider: model.provider.as_str().to_owned(),
      priced: model.cost.input > 0.0 || model.cost.output > 0.0,
    }
  }
}

enum End {
  Done {
    reason: DoneReason,
    message: AssistantMessage,
  },
  Failed(Option<AssistantMessageEvent>),
  Abandoned,
}

pub(super) fn terminal_event(message: AssistantMessage) -> AssistantMessageEvent {
  let reason = match message.stop_reason {
    StopReason::Stop => DoneReason::Stop,
    StopReason::Length => DoneReason::Length,
    StopReason::ToolUse => DoneReason::ToolUse,
    StopReason::Deferred => DoneReason::Deferred,
    StopReason::Aborted => {
      return AssistantMessageEvent::Error {
        reason: ErrorReason::Aborted,
        error: message,
      }
    }
    StopReason::Error | StopReason::Pending => {
      return AssistantMessageEvent::Error {
        reason: ErrorReason::Error,
        error: message,
      }
    }
  };
  AssistantMessageEvent::Done { reason, message }
}

pub(super) struct Request<O> {
  pub(super) gate: Arc<BudgetGate>,
  pub(super) model: Model,
  pub(super) inner: Row<O>,
  pub(super) sink: WeakAssistantMessageEventStream,
}

struct Granted {
  held: Held,
  report: BudgetReport,
  context: TranscriptContext,
  asked: tokio::time::Instant,
}

struct Finale {
  input: u64,
  target: String,
  again: Option<Again>,
}

struct Again {
  keep: BudgetAmounts,
  offers: Vec<BudgetAmounts>,
}

enum Turn<O> {
  Side,
  Work { finale: Finale, options: O },
  Final(Opened),
}

enum Opened {
  No,
  Yes,
  Streamed(Box<Streamed>),
}

#[derive(Default)]
struct Seen {
  count: usize,
  open: Vec<usize>,
}

impl Seen {
  fn see(&mut self, event: &AssistantMessageEvent) {
    match event {
      AssistantMessageEvent::TextStart { content_index, .. }
      | AssistantMessageEvent::ThinkingStart { content_index, .. }
      | AssistantMessageEvent::ToolCallStart { content_index, .. } => {
        self.count = self.count.max(content_index + 1);
        self.open.push(*content_index);
      }
      AssistantMessageEvent::TextEnd { content_index, .. }
      | AssistantMessageEvent::ThinkingEnd { content_index, .. }
      | AssistantMessageEvent::ToolCallEnd { content_index, .. } => {
        self.open.retain(|open| open != content_index);
      }
      AssistantMessageEvent::Start { .. }
      | AssistantMessageEvent::PromptProgress { .. }
      | AssistantMessageEvent::TextDelta { .. }
      | AssistantMessageEvent::ThinkingDelta { .. }
      | AssistantMessageEvent::ToolCallDelta { .. }
      | AssistantMessageEvent::Done { .. }
      | AssistantMessageEvent::Error { .. } => {}
    }
  }
}

struct Streamed {
  partial: Partial,
  shown: AssistantMessage,
  offset: usize,
}

impl Streamed {
  fn cut(partial: Partial, seen: Seen, sink: &WeakAssistantMessageEventStream) -> Self {
    let mut shown = partial.snapshot();
    if shown.content.len() > seen.count {
      shown.content.truncate(seen.count);
      partial.replace(&shown);
    }
    for content_index in seen.open {
      let end = match shown.content.get(content_index) {
        Some(AssistantContentBlock::Text(text)) => AssistantMessageEvent::TextEnd {
          content_index,
          content: text.text.to_string(),
          partial: partial.clone(),
        },
        Some(AssistantContentBlock::Thinking(thinking)) => AssistantMessageEvent::ThinkingEnd {
          content_index,
          content: thinking.thinking.to_string(),
          partial: partial.clone(),
        },
        Some(AssistantContentBlock::ToolCall(_)) | None => continue,
      };
      sink.push(end);
    }
    Streamed {
      partial,
      offset: seen.count,
      shown,
    }
  }

  fn follow(&mut self, mut event: AssistantMessageEvent) -> AssistantMessageEvent {
    let offset = self.offset;
    let shown = &mut self.shown;
    let answer = match &mut event {
      AssistantMessageEvent::PromptProgress { partial, .. } => {
        partial.read(|answer| follow_fields(shown, answer));
        partial
      }
      AssistantMessageEvent::TextDelta {
        content_index,
        partial,
        ..
      }
      | AssistantMessageEvent::ThinkingDelta {
        content_index,
        partial,
        ..
      }
      | AssistantMessageEvent::ToolCallDelta {
        content_index,
        partial,
        ..
      } => {
        partial.read(|answer| follow_block(shown, answer, offset, *content_index));
        *content_index += offset;
        partial
      }
      AssistantMessageEvent::TextStart {
        content_index,
        partial,
      }
      | AssistantMessageEvent::TextEnd {
        content_index,
        partial,
        ..
      }
      | AssistantMessageEvent::ThinkingStart {
        content_index,
        partial,
      }
      | AssistantMessageEvent::ThinkingEnd {
        content_index,
        partial,
        ..
      }
      | AssistantMessageEvent::ToolCallStart {
        content_index,
        partial,
      }
      | AssistantMessageEvent::ToolCallEnd {
        content_index,
        partial,
        ..
      } => {
        partial.read(|answer| follow_all(shown, answer, offset));
        *content_index += offset;
        partial
      }
      AssistantMessageEvent::Start { .. }
      | AssistantMessageEvent::Done { .. }
      | AssistantMessageEvent::Error { .. } => return event,
    };
    answer.clone_from(&self.partial);
    self.partial.publish(&self.shown, &event);
    event
  }

  fn finish(&self, mut message: AssistantMessage) -> AssistantMessage {
    let answer = std::mem::take(&mut message.content);
    message.content = self.shown.content[..self.offset]
      .iter()
      .filter(|block| match block {
        AssistantContentBlock::Text(_) | AssistantContentBlock::Thinking(_) => true,
        AssistantContentBlock::ToolCall(_) => false,
      })
      .cloned()
      .chain(answer)
      .collect();
    message
  }
}

fn follow_fields(shown: &mut AssistantMessage, answer: &AssistantMessage) {
  let AssistantMessage {
    content: _,
    api,
    provider,
    model,
    response_model,
    response_id,
    provider_thinking_level,
    thinking_level,
    diagnostics,
    usage,
    stop_reason,
    deferred,
    error_message,
    raw_stop_reason,
    end_turn,
    timestamp,
    duration_ms,
    timing,
  } = answer;
  shown.api.clone_from(api);
  shown.provider.clone_from(provider);
  shown.model.clone_from(model);
  shown.response_model.clone_from(response_model);
  shown.response_id.clone_from(response_id);
  shown
    .provider_thinking_level
    .clone_from(provider_thinking_level);
  shown.thinking_level.clone_from(thinking_level);
  shown.diagnostics.clone_from(diagnostics);
  shown.usage.clone_from(usage);
  shown.stop_reason.clone_from(stop_reason);
  shown.deferred.clone_from(deferred);
  shown.error_message.clone_from(error_message);
  shown.raw_stop_reason.clone_from(raw_stop_reason);
  shown.end_turn.clone_from(end_turn);
  shown.timestamp.clone_from(timestamp);
  shown.duration_ms.clone_from(duration_ms);
  shown.timing.clone_from(timing);
}

fn follow_block(
  shown: &mut AssistantMessage,
  answer: &AssistantMessage,
  offset: usize,
  index: usize,
) {
  match (
    shown.content.get_mut(offset + index),
    answer.content.get(index),
  ) {
    (Some(AssistantContentBlock::Text(target)), Some(AssistantContentBlock::Text(source))) => {
      target.text = Arc::clone(&source.text);
      target.text_signature.clone_from(&source.text_signature);
    }
    (
      Some(AssistantContentBlock::Thinking(target)),
      Some(AssistantContentBlock::Thinking(source)),
    ) => {
      target.thinking = Arc::clone(&source.thinking);
      target
        .thinking_signature
        .clone_from(&source.thinking_signature);
    }
    (
      Some(AssistantContentBlock::ToolCall(target)),
      Some(AssistantContentBlock::ToolCall(source)),
    ) => {
      target.clone_from(source);
    }
    (
      Some(
        AssistantContentBlock::Text(_)
        | AssistantContentBlock::Thinking(_)
        | AssistantContentBlock::ToolCall(_),
      )
      | None,
      Some(_) | None,
    ) => return follow_all(shown, answer, offset),
  }
  follow_fields(shown, answer);
}

fn follow_all(shown: &mut AssistantMessage, answer: &AssistantMessage, offset: usize) {
  shown.content.truncate(offset);
  shown.content.extend(answer.content.iter().cloned());
  follow_fields(shown, answer);
}

struct Stopped<O> {
  context: TranscriptContext,
  options: O,
  finale: Finale,
  opened: Opened,
  report: BudgetReport,
}

impl<O: GatedOptions> Request<O> {
  fn refuse(&self, text: String) {
    self.fail(
      ErrorReason::Error,
      StopReason::Error,
      text,
      Some(vec![AssistantMessageDiagnostic {
        kind: DiagnosticKind::parse(BUDGET_REFUSAL_DIAGNOSTIC),
        error: None,
        details: None,
      }]),
    );
  }

  fn cancelled(&self, options: &O) -> bool {
    if self.sink.is_closed() {
      return true;
    }
    if options
      .stream()
      .request
      .signal
      .as_ref()
      .is_some_and(AbortSignal::aborted)
    {
      self.fail(
        ErrorReason::Aborted,
        StopReason::Aborted,
        "Request was aborted".to_owned(),
        None,
      );
      return true;
    }
    false
  }

  fn fail(
    &self,
    reason: ErrorReason,
    stop_reason: StopReason,
    text: String,
    diagnostics: Option<Vec<AssistantMessageDiagnostic>>,
  ) {
    let model = &self.model;
    self.sink.push(AssistantMessageEvent::Error {
      reason,
      error: AssistantMessage {
        content: Vec::new(),
        api: model.api.clone(),
        provider: model.provider.clone(),
        model: model.id.clone(),
        response_model: None,
        response_id: None,
        provider_thinking_level: None,
        thinking_level: None,
        diagnostics,
        usage: Usage::default(),
        stop_reason,
        deferred: None,
        error_message: Some(text),
        raw_stop_reason: None,
        end_turn: None,
        timestamp: now_millis(),
        duration_ms: None,
        timing: None,
      },
    });
  }

  async fn pass(&self, context: &TranscriptContext, mut options: O) {
    if self.cancelled(&options) {
      return;
    }
    let cancellation = StreamCancellation::new(options.stream_mut().request.signal.take());
    options.stream_mut().request.signal = Some(cancellation.signal().clone());
    let inner = (self.inner)(&self.model, context, options);
    let mut events = inner.events();
    loop {
      let event = tokio::select! {
        biased;
        () = self.sink.closed() => return,
        event = events.next() => event,
      };
      let Some(event) = event else {
        break;
      };
      self.sink.push(event);
    }
    self.sink.end(inner.result().now_or_never());
  }

  fn max_output(&self) -> u64 {
    if self.model.max_tokens == 0 {
      self.model.context_window.max(MIN_CAP)
    } else {
      self.model.max_tokens
    }
  }

  fn cost_facts(&self, options: &O) -> CostFacts<'_> {
    let model = &self.model;
    let budget_ms = self
      .gate
      .reports
      .borrow()
      .as_ref()
      .and_then(|report| report.limits.time_ms);
    CostFacts {
      cost: &model.cost,
      price_multiplier: options
        .service_tier()
        .and_then(|tier| service_tier_multiplier(model.into(), tier))
        .unwrap_or(1.0),
      cache_write_1h_multiplier: cache_write_1h_multiplier(&model.id),
      output_extra: options.output_extra(model),
      max_output: self.max_output(),
      final_ms: final_time_ms(budget_ms, self.gate.longest_request_ms()),
    }
  }

  pub(super) async fn run(self, context: TranscriptContext, mut options: O) {
    if self.cancelled(&options) {
      return;
    }
    let model = &self.model;
    let facts = self.cost_facts(&options);
    let want_cap = options
      .stream()
      .max_tokens
      .unwrap_or(facts.max_output)
      .clamp(1, facts.max_output);
    #[expect(
      clippy::cast_possible_truncation,
      clippy::cast_sign_loss,
      reason = "a positive duration, held far below 2^53 ms"
    )]
    let deadline_ms = options
      .stream()
      .request
      .timeout_ms
      .filter(|timeout| *timeout > 0.0)
      .map_or(DEFAULT_DEADLINE_MS, |timeout| {
        timeout.min(1e12).ceil() as u64
      });
    let tokenizer = model_tokenizer(model);
    let input = prompt_tokens(&tokenizer, context.messages());
    let (own_keep, caps, mut offered) = offers(&facts, input, want_cap, deadline_ms);
    let agent_turn = declares_tools(&context);
    let mut finale = Finale {
      input,
      target: format!("{}/{}", model.provider, model.id),
      again: None,
    };
    let (use_, keep) = if agent_turn {
      self.gate.set_keep(own_keep);
      self.gate.step_started(now_millis());
      let first = offered[offered.len() - 1];
      *self
        .gate
        .turn
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = first;
      let gate = Arc::clone(&self.gate);
      let seen = SeenModel::from(model);
      let checked = tokio::task::spawn_blocking(move || gate.check_work(&seen, first, own_keep))
        .await
        .unwrap_or_else(|error| Err(self.gate.task_failed(error).into()));
      match checked {
        Err(error) => {
          return self.refuse(notices::ledger_failed("the request was not sent", &error));
        }
        Ok(Checked::Go) => {}
        Ok(Checked::Floor(text)) => return self.refuse(text),
        Ok(Checked::Plan(plan)) => {
          return self
            .final_answer(context, options, &tokenizer, finale, Opened::No, |cap| {
              notices::plan_wrap_text(&plan, cap)
            })
            .await;
        }
      }
      (Use::Work, own_keep)
    } else {
      for offer in &mut offered {
        offer.requests = 0;
      }
      (Use::Side, self.gate.keep())
    };
    let asked_at = tokio::time::Instant::now();
    let reserved = self
      .gate
      .reserve(
        use_,
        format!("model:{}", finale.target),
        request_key(&options),
        keep,
        offered,
        REQUEST_MIN_MS,
      )
      .await;
    let (granted, turn) = match reserved {
      Ok(Admission::Pass) => return self.pass(&context, options).await,
      Err(error) => return self.refuse(notices::ledger_failed("the request was not sent", &error)),
      Ok(Admission::Granted {
        held,
        report,
        offers,
      }) => {
        let reservation = &held.reservation;
        options.stream_mut().max_tokens = Some(caps[reservation.index]);
        let turn = if agent_turn {
          if reservation.low {
            let keep = self.gate.keep();
            self.gate.tell_next(NoticeKind::Low, &report, || {
              notices::low_text(&report, keep)
            });
          }
          if reservation.amount.time_ms < offers[reservation.index].time_ms {
            finale.again = Some(Again { keep, offers });
          }
          Turn::Work {
            finale,
            options: options.clone(),
          }
        } else {
          Turn::Side
        };
        let granted = Granted {
          held,
          report,
          context,
          asked: asked_at,
        };
        (granted, turn)
      }
      Ok(Admission::Refused { short, report }) => {
        if !agent_turn {
          return self.refuse(notices::request_refused(short));
        }
        return self
          .final_answer(context, options, &tokenizer, finale, Opened::No, |cap| {
            notices::wrap_up_text(short, &report, cap)
          })
          .await;
      }
    };
    if let Some(stopped) = self.send(granted, &tokenizer, options, turn).await {
      let Stopped {
        context,
        options,
        mut finale,
        opened,
        report,
      } = stopped;
      let (short, report) = self
        .stopped_short(&finale.target, finale.again.take(), report)
        .await;
      self
        .final_answer(context, options, &tokenizer, finale, opened, |cap| {
          notices::wrap_up_text(short, &report, cap)
        })
        .await;
    }
  }

  async fn stopped_short(
    &self,
    target: &str,
    again: Option<Again>,
    report: BudgetReport,
  ) -> (&'static str, BudgetReport) {
    let time = BudgetDimension::Time.label();
    let Some(Again { keep, offers }) = again else {
      return (time, report);
    };
    let asked = self
      .gate
      .reserve(
        Use::Work,
        format!("model:{target}"),
        None,
        keep,
        offers,
        REQUEST_MIN_MS,
      )
      .await;
    match asked {
      Ok(Admission::Refused { short, report }) => (short, report),
      Ok(Admission::Granted { held, report, .. }) => {
        held.settle(BudgetAmounts::default()).await;
        (time, self.gate.reports.borrow().clone().unwrap_or(report))
      }
      Ok(Admission::Pass) => (time, report),
      Err(error) => {
        tracing::warn!(%error, "the stopped turn's work was not asked again");
        (time, report)
      }
    }
  }

  async fn final_answer(
    self,
    context: TranscriptContext,
    mut options: O,
    tokenizer: &Tokenizer,
    finale: Finale,
    opened: Opened,
    notice: impl Fn(u64) -> String,
  ) {
    if self.cancelled(&options) {
      return;
    }
    let Finale {
      input,
      target,
      again: _,
    } = finale;
    let max_output = self.max_output();
    let mut final_caps: Vec<u64> = Vec::with_capacity(4);
    for cap in [FINAL_CAP, FINAL_CAP / 2, FINAL_CAP / 4, FINAL_MIN_CAP] {
      let cap = cap.min(max_output);
      if !final_caps.contains(&cap) {
        final_caps.push(cap);
      }
    }
    let longest = Message::User(UserMessage {
      content: UserContent::Text(notice(final_caps[0])),
      timestamp: now_millis(),
    });
    let input = input
      .saturating_add(message_tokens(tokenizer, &longest))
      .saturating_add(FRAMING_TOKENS);
    let facts = self.cost_facts(&options);
    let answers = final_caps
      .iter()
      .map(|cap| facts.amount(input, *cap, facts.final_ms))
      .collect();
    let asked_at = tokio::time::Instant::now();
    let answered = self
      .gate
      .reserve(
        Use::Final,
        format!("final:{target}"),
        request_key(&options),
        BudgetAmounts::default(),
        answers,
        FINAL_MIN_MS,
      )
      .await;
    match answered {
      Ok(Admission::Pass) => self.pass(&context, options).await,
      Err(error) => self.refuse(notices::ledger_failed("the request was not sent", &error)),
      Ok(Admission::Refused { short, .. }) => self.refuse(notices::request_refused(short)),
      Ok(Admission::Granted {
        held,
        report: granted,
        ..
      }) => {
        let cap = final_caps[held.reservation.index];
        let notice = notice(cap);
        self
          .gate
          .tell(NoticeKind::WrapUp, &granted, || notice.clone());
        let mut messages = context.into_messages();
        messages.push(Message::User(UserMessage {
          content: UserContent::Text(notice),
          timestamp: now_millis(),
        }));
        options.disable_tools();
        options.stream_mut().max_tokens = Some(cap);
        let context = TranscriptContext::from_normalized_messages(messages);
        let granted = Granted {
          held,
          report: granted,
          context,
          asked: asked_at,
        };
        self
          .send(granted, tokenizer, options, Turn::Final(opened))
          .await;
      }
    }
  }

  async fn send(
    &self,
    granted: Granted,
    tokenizer: &Tokenizer,
    mut options: O,
    mut turn: Turn<O>,
  ) -> Option<Stopped<O>> {
    let Granted {
      held,
      report,
      context,
      asked,
    } = granted;
    let model = &self.model;
    let stop_at = report
      .deadline_ms
      .map(|_| asked + Duration::from_millis(held.reservation.amount.time_ms));
    let stopper = StreamCancellation::new(options.stream_mut().request.signal.take());
    options.stream_mut().request.signal = Some(stopper.signal().clone());
    if self.cancelled(&options) {
      held.settle(BudgetAmounts::default()).await;
      return None;
    }
    let sent = tokio::time::Instant::now();
    let response = (self.inner)(model, &context, options);
    let mut events = response.events();
    let stop = async {
      if let Some(at) = stop_at {
        tokio::time::sleep_until(at).await;
      } else {
        let () = std::future::pending().await;
      }
    };
    tokio::pin!(stop);
    let mut timed_out = false;
    let mut started: Option<Partial> = None;
    let mut content = false;
    let mut seen = Seen::default();
    let end = loop {
      let event = tokio::select! {
          biased;
          () = self.sink.closed() => {
              stopper.cancel();
              break End::Abandoned;
          }
          () = &mut stop, if !timed_out => {
              timed_out = true;
              stopper.cancel();
              continue;
          }
          event = events.next() => event,
      };
      let Some(event) = event.or_else(|| response.result().now_or_never().map(terminal_event))
      else {
        break End::Failed(None);
      };
      match event {
        AssistantMessageEvent::Done { reason, message } => break End::Done { reason, message },
        AssistantMessageEvent::Error { .. } => break End::Failed(Some(event)),
        AssistantMessageEvent::Start { partial } => {
          started = Some(partial.clone());
          match turn {
            Turn::Final(Opened::Yes | Opened::Streamed(_)) => {}
            Turn::Side | Turn::Work { .. } | Turn::Final(Opened::No) => {
              self.sink.push(AssistantMessageEvent::Start { partial });
            }
          }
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
        | AssistantMessageEvent::ToolCallEnd { .. } => {
          content |= !matches!(event, AssistantMessageEvent::PromptProgress { .. });
          match &mut turn {
            Turn::Final(Opened::Streamed(streamed)) => {
              self.sink.push(streamed.follow(event));
            }
            Turn::Side | Turn::Work { .. } | Turn::Final(Opened::No | Opened::Yes) => {
              seen.see(&event);
              self.sink.push(event);
            }
          }
        }
      }
    };

    drop(events);
    drop(response);

    let (spend, last) = match end {
      End::Abandoned => {
        let spend = match &started {
          Some(partial) => {
            let streamed = partial.snapshot();
            failed_spend(
              &model.cost,
              tokenizer,
              &streamed.usage,
              &streamed,
              held.full(),
            )
          }
          None => BudgetAmounts {
            requests: 1,
            ..held.full()
          },
        };
        held.settle(spend).await;
        return None;
      }
      End::Done {
        reason,
        mut message,
      } => {
        if let (DoneReason::Deferred, Some(handle)) = (reason, message.deferred.as_ref()) {
          self.gate.park_deferred(deferred_key(handle), held);
          self
            .sink
            .push(AssistantMessageEvent::Done { reason, message });
          return None;
        }
        if !matches!(turn, Turn::Side) {
          let ms = sent.elapsed().as_millis();
          self
            .gate
            .request_ended(u64::try_from(ms).unwrap_or(u64::MAX));
          if let Turn::Final(Opened::Streamed(streamed)) = &turn {
            message = streamed.finish(message);
          }
          let answered = matches!(turn, Turn::Final(_))
            && matches!(reason, DoneReason::Stop | DoneReason::Length);
          self.gate.final_answered.store(answered, Ordering::Relaxed);
        }
        (
          actual_spend(&message.usage),
          Some(AssistantMessageEvent::Done { reason, message }),
        )
      }
      End::Failed(last) => {
        let spend = match &started {
          None if !timed_out && stopper.signal().aborted() => BudgetAmounts {
            requests: 1,
            ..held.full()
          },
          None => BudgetAmounts {
            requests: 1,
            ..BudgetAmounts::default()
          },
          Some(partial) => {
            let streamed = partial.snapshot();
            let reported = last
              .as_ref()
              .and_then(AssistantMessageEvent::terminal_message)
              .map_or(&streamed.usage, |message| &message.usage);
            failed_spend(&model.cost, tokenizer, reported, &streamed, held.full())
          }
        };
        if timed_out && !self.sink.is_closed() {
          held.settle(spend).await;
          return match turn {
            Turn::Work { finale, options } => {
              let opened = match started {
                Some(partial) if content => {
                  Opened::Streamed(Box::new(Streamed::cut(partial, seen, &self.sink)))
                }
                Some(_) => Opened::Yes,
                None => Opened::No,
              };
              Some(Stopped {
                context,
                options,
                finale,
                opened,
                report: self.gate.reports.borrow().clone().unwrap_or(report),
              })
            }
            Turn::Side | Turn::Final(_) => {
              self.refuse(notices::REQUEST_STOPPED.to_owned());
              None
            }
          };
        }
        (spend, last)
      }
    };
    held.settle(spend).await;
    if let Some(last) = last {
      self.sink.push(last);
    }
    self.sink.end(None);
    None
  }
}
