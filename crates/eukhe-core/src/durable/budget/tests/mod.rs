use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use eukhe_ai::api::{FetchDeferredFn, StreamSimpleFn};
use eukhe_ai::models::{create_models, CreateModelsOptions, Models, ModelsSimpleStreamOptions};
use eukhe_ai::providers::faux::{
  faux_assistant_message, faux_provider, faux_text, faux_thinking, faux_tool_call,
  FauxAssistantMessageOptions, FauxModelDefinition, FauxProviderHandle, FauxResponseStep,
  RegisterFauxProviderOptions,
};
use eukhe_ai::types::{DeferredFetchOptions, SimpleStreamOptions};
use eukhe_ai::utils::assistant_message_frame::{
  reduce_assistant_message_frames, AssistantMessageFrameEncoder,
};
use eukhe_ai::utils::context_tokens::{context_tokens, model_tokenizer};
use eukhe_ai::utils::event_stream::AssistantMessageEventStream;
use eukhe_ai::utils::overflow::is_context_overflow;
use eukhe_ai::utils::retry::{is_retryable_assistant_error, BUDGET_REFUSAL_DIAGNOSTIC};
use eukhe_ai::utils::transcript::normalize_context;
use eukhe_budget::{actual_spend, mask, Ledger, Reserved, Use, REQUEST_MIN_MS};
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_types::budget::{
  BudgetAmounts, BudgetDimension, BudgetLimits, BudgetPhase, BudgetReport, BudgetSources,
  LimitSource, RunKind,
};
use eukhe_types::pi_ai::{
  AssistantContentBlock, AssistantMessage, AssistantMessageEvent, Context as PiContext,
  DeferredHandle, DiagnosticKind, DoneReason, ErrorReason, Message, ModelCost, ModelCostTier,
  Partial, StopReason, Tool, ToolChoice, Usage, UserContent, UserMessage,
};
use futures::StreamExt as _;
use tempfile::TempDir;
use tokio::sync::watch;

use super::gate::{offers, CostFacts, FRAMING_TOKENS};
use super::notices::{self, Notice, NoticeKind};
use super::tools::ToolOutcome;
use super::{wrap_models_with_budget, BudgetGate, FIRST_TURN};

const NOW_MS: u64 = 1_800_000_000_000;

fn fixed_clock() -> u64 {
  NOW_MS
}

static MOVING_MS: AtomicU64 = AtomicU64::new(NOW_MS);

static MOVING_CLOCK_OWNER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn moving_clock() -> u64 {
  MOVING_MS.load(Ordering::SeqCst)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Received {
  max_tokens: Option<u64>,
  tool_choice: Option<ToolChoice>,
  /// The text of the last message, when it is a user's text.
  last: Option<String>,
}

struct Fixture {
  dir: TempDir,
  gate: Arc<BudgetGate>,
  models: Models,
  faux: FauxProviderHandle,
  received: Arc<Mutex<Vec<Received>>>,
  notices: Arc<Mutex<Vec<Notice>>>,
}

enum Answer {
  /// The faux provider's scripted responses.
  Faux,
  /// This stream function instead of the faux provider's.
  Row(StreamSimpleFn),
  /// This stream function, and this fetch of deferred responses.
  Deferred(StreamSimpleFn, FetchDeferredFn),
}

#[derive(Clone, Copy)]
enum Clock {
  Real,
  Fixed,
  /// [`moving_clock`].
  Moving,
}

impl Fixture {
  fn new() -> Self {
    Self::build(Answer::Faux, Clock::Real)
  }

  fn build(answer: Answer, clock: Clock) -> Self {
    Self::with_provider(answer, clock, RegisterFauxProviderOptions::default())
  }

  fn priced(cost: ModelCost) -> Self {
    Self::with_provider(
      Answer::Faux,
      Clock::Real,
      RegisterFauxProviderOptions {
        models: Some(vec![FauxModelDefinition {
          id: "priced".into(),
          cost: Some(cost),
          context_window: Some(1_000_000),
          max_tokens: Some(16_384),
          ..FauxModelDefinition::default()
        }]),
        ..RegisterFauxProviderOptions::default()
      },
    )
  }

  fn with_provider(answer: Answer, clock: Clock, options: RegisterFauxProviderOptions) -> Self {
    let dir = TempDir::new().unwrap();
    let agent_dir = dir.path().join("agent");
    std::fs::create_dir_all(&agent_dir).unwrap();
    let ledger = Ledger::of(&agent_dir.join("budgets"), "session");
    let gate = match clock {
      Clock::Real => BudgetGate::open(&agent_dir, "session", None),
      Clock::Fixed | Clock::Moving => Arc::new(BudgetGate {
        ledger: ledger.with_clock(match clock {
          Clock::Fixed | Clock::Real => fixed_clock,
          Clock::Moving => moving_clock,
        }),
        reports: watch::Sender::new(None),
        keep: Mutex::default(),
        told: Mutex::default(),
        notices: OnceLock::new(),
        deferred: Mutex::default(),
        lost: Mutex::default(),
        steps: Mutex::default(),
        turn: Mutex::new(FIRST_TURN),
        final_answered: std::sync::atomic::AtomicBool::new(false),
        runs: super::runs::Runs::default(),
      }),
    };
    let notices = Arc::new(Mutex::new(Vec::new()));
    let told = Arc::clone(&notices);
    gate.deliver_notices(Arc::new(move |notice| told.lock().unwrap().push(notice)));
    let faux = faux_provider(options);
    let models = create_models(CreateModelsOptions::default());
    let mut provider = faux.provider.clone();
    match answer {
      Answer::Faux => {}
      Answer::Row(row) => provider.stream_simple = row,
      Answer::Deferred(row, fetch) => {
        provider.stream_simple = row;
        provider.fetch_deferred = Some(fetch);
      }
    }
    models.set_provider(provider);
    wrap_models_with_budget(&models, &gate);
    Self {
      dir,
      gate,
      models,
      faux,
      received: Arc::default(),
      notices,
    }
  }

  fn agent_dir(&self) -> std::path::PathBuf {
    self.dir.path().join("agent")
  }

  async fn request(&self, context: PiContext) -> AssistantMessage {
    let received = Arc::clone(&self.received);
    self.faux.set_responses(vec![FauxResponseStep::factory(
      move |context, options, _state, _model| {
        received.lock().unwrap().push(Received {
          max_tokens: options.and_then(|options| options.stream.max_tokens),
          tool_choice: options.and_then(|options| options.tool_choice.clone()),
          last: context.messages().last().and_then(|last| match last {
            Message::User(UserMessage {
              content: UserContent::Text(text),
              ..
            }) => Some(text.clone()),
            Message::User(_)
            | Message::System(_)
            | Message::Assistant(_)
            | Message::ToolResult(_) => None,
          }),
        });
        Ok(faux_assistant_message(
          "done",
          FauxAssistantMessageOptions::default(),
        ))
      },
    )]);
    self.send(context).await
  }

  async fn send(&self, context: PiContext) -> AssistantMessage {
    if context.tools.is_some() {
      self.deliver_due();
    }
    self
      .models
      .complete_simple(
        &self.faux.get_model(),
        context,
        ModelsSimpleStreamOptions::from(SimpleStreamOptions::default()),
      )
      .await
  }

  fn deliver_due(&self) {
    let due = self.gate.due();
    self.notices.lock().unwrap().extend(due);
  }

  fn input_tokens(&self, context: &PiContext) -> u64 {
    let normalized = normalize_context(context.clone());
    let tokenizer = model_tokenizer(&self.faux.get_model());
    context_tokens(&tokenizer, normalized.messages()).tokens
      + FRAMING_TOKENS * normalized.messages().len() as u64
  }

  fn received(&self) -> Vec<Received> {
    self.received.lock().unwrap().clone()
  }

  fn told(&self) -> Vec<(NoticeKind, String)> {
    self
      .notices
      .lock()
      .unwrap()
      .iter()
      .map(|notice| (notice.kind, notice.request_id.clone()))
      .collect()
  }
}

#[tokio::test]
async fn dropping_a_public_work_consumer_charges_unknown_spend_without_a_final_send() {
  tokio::time::timeout(std::time::Duration::from_secs(1), async {
    let (started, mut requests) = tokio::sync::mpsc::channel(1);
    let row: StreamSimpleFn = Arc::new(move |_, _, options| {
      let stream = AssistantMessageEventStream::new();
      started
        .try_send((options.stream.request.signal.unwrap(), stream.clone()))
        .expect("one provider start is observed at a time");
      stream
    });
    let fixture = Fixture::build(Answer::Row(row), Clock::Real);
    fixture
      .gate
      .set(BudgetLimits {
        tokens: Some(1_000_000),
        time_ms: Some(300_000),
        ..BudgetLimits::default()
      })
      .unwrap();
    let context = agent("summarize");
    let mut reports = fixture.gate.watch();
    let stream = fixture.models.stream_simple(
      &fixture.faux.get_model(),
      context,
      SimpleStreamOptions::default().into(),
    );
    let (signal, _parked) = requests.recv().await.unwrap();
    let held = fixture.gate.report().unwrap().held;
    assert!(held.tokens > 0);
    drop(stream);
    signal.cancelled().await;
    let settled = reports
      .wait_for(|report| {
        report.as_ref().is_some_and(|report| {
          report.held == BudgetAmounts::default() && report.spent.requests == 1
        })
      })
      .await
      .unwrap()
      .clone()
      .unwrap();
    assert_eq!(
      settled.spent.tokens, held.tokens,
      "unknown provider spend stays charged"
    );
    assert!(fixture.gate.audit().unwrap().exact());
    assert!(
      matches!(
        requests.try_recv(),
        Err(tokio::sync::mpsc::error::TryRecvError::Empty)
      ),
      "losing the consumer is not a Work-to-Final timeout or another send"
    );
  })
  .await
  .expect("consumer cancellation settles the reservation without waiting for a provider event");
}

#[tokio::test]
async fn cloned_public_budget_handles_and_into_result_receive_the_terminal_response() {
  tokio::time::timeout(std::time::Duration::from_secs(1), async {
    let (started, mut requests) = tokio::sync::mpsc::channel(1);
    let row: StreamSimpleFn = Arc::new(move |_, _, options| {
      let stream = AssistantMessageEventStream::new();
      started
        .try_send((options.stream.request.signal.unwrap(), stream.clone()))
        .expect("one provider start is observed at a time");
      stream
    });
    let fixture = Fixture::build(Answer::Row(row), Clock::Real);
    fixture.gate.set(tokens(1_000_000)).unwrap();
    let stream = fixture.models.stream_simple(
      &fixture.faux.get_model(),
      agent("summarize"),
      SimpleStreamOptions::default().into(),
    );
    let remaining = stream.clone();
    let events = stream.events();
    drop(stream);
    drop(events);
    let (signal, sink) = requests.recv().await.unwrap();
    assert!(!signal.aborted());
    sink.end(Some(message("done", Usage::default())));
    assert_eq!(remaining.into_result().await.stop_reason, StopReason::Stop);
    assert_eq!(
      fixture.gate.report().unwrap().held,
      BudgetAmounts::default()
    );
    assert_eq!(fixture.gate.report().unwrap().spent.requests, 1);
    assert!(fixture.gate.audit().unwrap().exact());
    assert!(matches!(
      requests.try_recv(),
      Err(tokio::sync::mpsc::error::TryRecvError::Empty)
    ));
  })
  .await
  .expect("independent public consumers preserve budget settlement and the final result");
}

fn tokens(tokens: u64) -> BudgetLimits {
  BudgetLimits {
    tokens: Some(tokens),
    ..BudgetLimits::default()
  }
}

fn report(limits: BudgetLimits) -> BudgetReport {
  BudgetReport {
    session_id: "session".to_owned(),
    agent_session_id: "session".to_owned(),
    limits,
    kind: Some(RunKind::Interactive),
    sources: BudgetDimension::ALL
      .into_iter()
      .filter(|dimension| limits.get(*dimension).is_some())
      .fold(BudgetSources::default(), |sources, dimension| {
        sources.with(dimension, LimitSource::Set)
      }),
    ..BudgetReport::default()
  }
}

fn long_chat() -> PiContext {
  chat(&"summarize ".repeat(10_000))
}

fn chat(text: &str) -> PiContext {
  PiContext {
    system_prompt: Some("You help.".to_owned()),
    messages: vec![Message::User(UserMessage {
      content: UserContent::Text(text.to_owned()),
      timestamp: 1,
    })],
    tools: None,
  }
}

fn agent(text: &str) -> PiContext {
  PiContext {
    tools: Some(vec![Tool {
      name: "probe".to_owned(),
      description: "Probe.".to_owned(),
      parameters: serde_json::json!({ "type": "object", "properties": {} }).into(),
      constrained_sampling: None,
      priority: 0,
    }]),
    ..chat(text)
  }
}

fn message(text: &str, usage: Usage) -> AssistantMessage {
  AssistantMessage {
    usage,
    ..faux_assistant_message(text, FauxAssistantMessageOptions::default())
  }
}

fn scripted(
  events: impl Fn() -> Vec<AssistantMessageEvent> + Send + Sync + 'static,
) -> StreamSimpleFn {
  Arc::new(move |_model, _context, _options| {
    let stream = AssistantMessageEventStream::new();
    for event in events() {
      stream.push(event);
    }
    stream.end(None);
    stream
  })
}

fn started_then_failed(text: &str, reported: Usage) -> Vec<AssistantMessageEvent> {
  let partial = Partial::new(message(text, Usage::default()));
  vec![
    AssistantMessageEvent::Start {
      partial: partial.clone(),
    },
    AssistantMessageEvent::TextDelta {
      content_index: 0,
      delta: text.to_owned(),
      partial,
    },
    AssistantMessageEvent::Error {
      reason: ErrorReason::Error,
      error: AssistantMessage {
        stop_reason: StopReason::Error,
        error_message: Some("connection reset".to_owned()),
        ..message(text, reported)
      },
    },
  ]
}

#[tokio::test]
async fn a_request_that_does_not_fit_is_not_sent_and_spends_nothing() {
  let fixture = Fixture::new();
  fixture.gate.set(tokens(9_000)).unwrap();
  let reply = fixture.request(long_chat()).await;
  assert_eq!(
    (
      reply.error_message,
      fixture.faux.state().call_count,
      fixture.gate.report()
    ),
    (
      Some("Budget exhausted (tokens): the request was not sent.".to_owned()),
      0,
      Some(BudgetReport {
        free: BudgetAmounts {
          tokens: 9_000,
          ..BudgetAmounts::default()
        },
        ..report(tokens(9_000))
      })
    )
  );
  assert_eq!(fixture.gate.phase(), Some(BudgetPhase::Working));
}

#[tokio::test]
async fn a_side_request_is_no_turn_of_the_agent() {
  let fixture = Fixture::new();
  let limits = BudgetLimits {
    tokens: Some(100_000),
    requests: Some(2),
    ..BudgetLimits::default()
  };
  fixture.gate.set(limits).unwrap();
  let title = fixture.request(chat("name this session")).await;
  let after_title = fixture.gate.report().map(|report| report.spent.requests);
  let work = fixture.request(agent("build it")).await;
  let last = fixture.request(agent("build more")).await;
  assert_eq!(
    (
      [title.error_message, work.error_message, last.error_message],
      after_title,
      fixture
        .received()
        .into_iter()
        .map(|received| received.tool_choice)
        .collect::<Vec<_>>(),
      fixture.gate.report().map(|report| report.spent.requests),
      fixture.gate.phase(),
      fixture.gate.audit().unwrap().exact()
    ),
    (
      [None, None, None],
      Some(0),
      vec![None, None, Some(ToolChoice::None)],
      Some(2),
      Some(BudgetPhase::WrapUp),
      true
    )
  );
}

#[tokio::test]
async fn a_request_that_fits_with_a_reduced_cap_is_sent_with_that_cap() {
  let fixture = Fixture::new();
  // An agent turn keeps its own final answer free: 16384 needs more than
  // 23552 tokens free, 8192 at most 15960.
  fixture.gate.set(tokens(20_000)).unwrap();
  fixture.request(agent("summarize")).await;
  assert_eq!(
    fixture.received(),
    vec![Received {
      max_tokens: Some(8_192),
      tool_choice: None,
      last: Some("summarize".to_owned()),
    }]
  );
}

#[tokio::test]
async fn a_request_holds_its_real_token_input_its_framing_and_its_cap() {
  let (release, released) = tokio::sync::watch::channel(false);
  let row: StreamSimpleFn = Arc::new(move |_model, _context, _options| {
    let stream = AssistantMessageEventStream::new();
    let sink = stream.clone();
    let mut released = released.clone();
    tokio::spawn(async move {
      let partial = Partial::new(message("", Usage::default()));
      sink.push(AssistantMessageEvent::Start { partial });
      drop(released.wait_for(|released| *released).await);
      sink.push(AssistantMessageEvent::Done {
        reason: DoneReason::Stop,
        message: message("done", Usage::default()),
      });
      sink.end(None);
    });
    stream
  });
  let fixture = Fixture::build(Answer::Row(row), Clock::Real);
  let limits = tokens(1_000_000);
  fixture.gate.set(limits).unwrap();
  let context = chat("summarize the design of this repository in two lines");
  let held = BudgetAmounts {
    tokens: fixture.input_tokens(&context) + 16_384,
    ..BudgetAmounts::default()
  };
  let mut watched = fixture.gate.watch();
  let sent = tokio::spawn({
    let models = fixture.models.clone();
    let model = fixture.faux.get_model();
    async move {
      models
        .complete_simple(
          &model,
          context,
          ModelsSimpleStreamOptions::from(SimpleStreamOptions::default()),
        )
        .await
    }
  });
  let in_flight = watched
    .wait_for(|report| report.as_ref().is_some_and(|report| report.held.tokens > 0))
    .await
    .unwrap()
    .clone();
  release.send(true).unwrap();
  sent.await.unwrap();
  assert_eq!(
    in_flight,
    Some(BudgetReport {
      free: BudgetAmounts {
        tokens: 1_000_000 - held.tokens,
        ..BudgetAmounts::default()
      },
      held,
      ..report(limits)
    })
  );
}

#[tokio::test]
async fn a_response_settles_at_its_usage_and_frees_the_rest() {
  let fixture = Fixture::new();
  let limits = tokens(100_000);
  fixture.gate.set(limits).unwrap();
  let reply = fixture.request(chat("summarize")).await;
  let spent = mask(actual_spend(&reply.usage), &limits);
  assert_ne!(spent, BudgetAmounts::default());
  let settled = BudgetReport {
    free: BudgetAmounts {
      tokens: 100_000 - spent.tokens,
      ..BudgetAmounts::default()
    },
    spent,
    ..report(limits)
  };
  let watched = fixture.gate.watch().borrow().clone();
  assert_eq!(
    (
      fixture.gate.report(),
      watched,
      fixture.gate.audit().unwrap().exact()
    ),
    (Some(settled.clone()), Some(settled), true)
  );
}

#[tokio::test]
async fn a_request_that_never_started_is_charged_only_its_request() {
  let fixture = Fixture::build(
    Answer::Row(scripted(|| {
      vec![AssistantMessageEvent::Error {
        reason: ErrorReason::Error,
        error: AssistantMessage {
          stop_reason: StopReason::Error,
          error_message: Some("503 Service Unavailable".to_owned()),
          ..message(
            "",
            Usage {
              input: 900,
              ..Usage::default()
            },
          )
        },
      }]
    })),
    Clock::Real,
  );
  let limits = BudgetLimits {
    tokens: Some(100_000),
    requests: Some(10),
    ..BudgetLimits::default()
  };
  fixture.gate.set(limits).unwrap();
  fixture.send(chat("summarize")).await;
  fixture.send(agent("summarize")).await;
  assert_eq!(
    fixture.gate.report(),
    Some(BudgetReport {
      free: BudgetAmounts {
        tokens: 100_000,
        requests: 9,
        ..BudgetAmounts::default()
      },
      spent: BudgetAmounts {
        requests: 1,
        ..BudgetAmounts::default()
      },
      ..report(limits)
    })
  );
}

#[tokio::test]
async fn a_started_request_that_failed_is_charged_what_was_reported() {
  let reported = Usage {
    input: 40,
    output: 500,
    ..Usage::default()
  };
  let fixture = Fixture::build(
    Answer::Row(scripted(move || {
      started_then_failed("half an answer", reported)
    })),
    Clock::Real,
  );
  let limits = tokens(100_000);
  fixture.gate.set(limits).unwrap();
  fixture.send(chat("summarize")).await;
  assert_eq!(
    fixture.gate.report(),
    Some(BudgetReport {
      free: BudgetAmounts {
        tokens: 100_000 - 540,
        ..BudgetAmounts::default()
      },
      spent: BudgetAmounts {
        tokens: 540,
        ..BudgetAmounts::default()
      },
      ..report(limits)
    })
  );
}

#[tokio::test]
async fn a_started_request_that_reported_nothing_is_charged_in_full() {
  let fixture = Fixture::build(
    Answer::Row(scripted(|| {
      started_then_failed("half an answer", Usage::default())
    })),
    Clock::Real,
  );
  let limits = tokens(100_000);
  fixture.gate.set(limits).unwrap();
  let context = chat("summarize");
  let full = fixture.input_tokens(&context) + 16_384;
  fixture.send(context).await;
  assert_eq!(
    fixture.gate.report(),
    Some(BudgetReport {
      free: BudgetAmounts {
        tokens: 100_000 - full,
        ..BudgetAmounts::default()
      },
      spent: BudgetAmounts {
        tokens: full,
        ..BudgetAmounts::default()
      },
      ..report(limits)
    })
  );
}

#[tokio::test(start_paused = true)]
async fn a_request_is_stopped_at_its_granted_time() {
  let aborted_at = Arc::new(Mutex::new(None));
  let seen = Arc::clone(&aborted_at);
  let row: StreamSimpleFn = Arc::new(move |_model, _context, options: SimpleStreamOptions| {
    let stream = AssistantMessageEventStream::new();
    let sink = stream.clone();
    let seen = Arc::clone(&seen);
    let started = tokio::time::Instant::now();
    let signal = options
      .stream
      .request
      .signal
      .expect("the gate's stop signal");
    tokio::spawn(async move {
      let partial = Partial::new(message("", Usage::default()));
      sink.push(AssistantMessageEvent::Start { partial });
      signal.cancelled().await;
      *seen.lock().unwrap() = Some(started.elapsed());
      sink.push(AssistantMessageEvent::Error {
        reason: ErrorReason::Aborted,
        error: AssistantMessage {
          stop_reason: StopReason::Aborted,
          ..message("", Usage::default())
        },
      });
      sink.end(None);
    });
    stream
  });
  let fixture = Fixture::build(Answer::Row(row), Clock::Fixed);
  fixture
    .gate
    .set(BudgetLimits {
      time_ms: Some(60_000),
      ..BudgetLimits::default()
    })
    .unwrap();
  let reply = fixture.send(chat("summarize")).await;
  assert_eq!(
    (
      reply.error_message,
      reply
        .diagnostics
        .unwrap_or_default()
        .into_iter()
        .map(|diagnostic| diagnostic.kind)
        .collect::<Vec<_>>(),
      *aborted_at.lock().unwrap(),
    ),
    (
      Some(notices::REQUEST_STOPPED.to_owned()),
      vec![DiagnosticKind::parse(BUDGET_REFUSAL_DIAGNOSTIC)],
      Some(std::time::Duration::from_millis(60_000)),
    )
  );
}

#[tokio::test(start_paused = true)]
async fn a_work_turn_stopped_at_its_granted_time_gives_the_final_answer() {
  let calls = Arc::new(AtomicUsize::new(0));
  let aborted_at = Arc::new(Mutex::new(None));
  let received = Arc::new(Mutex::new(Vec::new()));
  let row: StreamSimpleFn = {
    let aborted_at = Arc::clone(&aborted_at);
    let received = Arc::clone(&received);
    Arc::new(move |_model, context, options: SimpleStreamOptions| {
      received.lock().unwrap().push(Received {
        max_tokens: options.stream.max_tokens,
        tool_choice: options.tool_choice.clone(),
        last: context.messages().last().and_then(|last| match last {
          Message::User(UserMessage {
            content: UserContent::Text(text),
            ..
          }) => Some(text.clone()),
          Message::User(_)
          | Message::System(_)
          | Message::Assistant(_)
          | Message::ToolResult(_) => None,
        }),
      });
      let stream = AssistantMessageEventStream::new();
      let sink = stream.clone();
      if calls.fetch_add(1, Ordering::SeqCst) == 0 {
        // The work turn: the provider never answers until stopped.
        let aborted_at = Arc::clone(&aborted_at);
        let started = tokio::time::Instant::now();
        let signal = options
          .stream
          .request
          .signal
          .expect("the gate's stop signal");
        tokio::spawn(async move {
          let partial = Partial::new(message("", Usage::default()));
          sink.push(AssistantMessageEvent::Start { partial });
          signal.cancelled().await;
          *aborted_at.lock().unwrap() = Some(started.elapsed());
          sink.push(AssistantMessageEvent::Error {
            reason: ErrorReason::Aborted,
            error: AssistantMessage {
              stop_reason: StopReason::Aborted,
              ..message("", Usage::default())
            },
          });
          sink.end(None);
        });
      } else {
        let answer = message("wrapped up", Usage::default());
        sink.push(AssistantMessageEvent::Start {
          partial: Partial::new(answer.clone()),
        });
        sink.push(AssistantMessageEvent::Done {
          reason: DoneReason::Stop,
          message: answer,
        });
        sink.end(None);
      }
      stream
    })
  };
  let fixture = Fixture::build(Answer::Row(row), Clock::Fixed);
  fixture
    .gate
    .set(BudgetLimits {
      time_ms: Some(180_000),
      ..BudgetLimits::default()
    })
    .unwrap();
  let reply = fixture.send(agent("build it")).await;
  // The ledger's clock stands still: the notice shows the whole budget.
  let notice = "[budget] The time budget of this task is used up for work: 3m 0s left, too little for another step beside the final answer. Tools are no longer available. Give your final answer now: what is done, what is left, and that the time limit ended the work. At most 2048 output tokens.";
  let received = received.lock().unwrap().clone();
  assert_eq!(
    (
      reply.error_message,
      reply.content,
      *aborted_at.lock().unwrap(),
      received.len(),
      received.last().cloned(),
    ),
    (
      None,
      message("wrapped up", Usage::default()).content,
      Some(std::time::Duration::from_secs(135)),
      2,
      Some(Received {
        max_tokens: Some(2_048),
        tool_choice: Some(ToolChoice::None),
        last: Some(notice.to_owned()),
      }),
    )
  );
}

async fn kept_for_the_final_answer(
  budget_ms: u64,
  first_ms: u64,
) -> (u64, u64, Option<std::time::Duration>) {
  let calls = Arc::new(AtomicUsize::new(0));
  let aborted_at = Arc::new(Mutex::new(None));
  let row: StreamSimpleFn = {
    let aborted_at = Arc::clone(&aborted_at);
    Arc::new(move |_model, _context, options: SimpleStreamOptions| {
      let stream = AssistantMessageEventStream::new();
      let sink = stream.clone();
      let answer = message("done", Usage::default());
      let call = calls.fetch_add(1, Ordering::SeqCst);
      let aborted_at = Arc::clone(&aborted_at);
      let signal = options.stream.request.signal;
      tokio::spawn(async move {
        sink.push(AssistantMessageEvent::Start {
          partial: Partial::new(answer.clone()),
        });
        match call {
          0 => tokio::time::sleep(std::time::Duration::from_millis(first_ms)).await,
          1 => {
            // The second work request answers only when stopped.
            let started = tokio::time::Instant::now();
            signal.expect("the gate's stop signal").cancelled().await;
            *aborted_at.lock().unwrap() = Some(started.elapsed());
            sink.push(AssistantMessageEvent::Error {
              reason: ErrorReason::Aborted,
              error: AssistantMessage {
                stop_reason: StopReason::Aborted,
                ..answer
              },
            });
            sink.end(None);
            return;
          }
          // Its final answer.
          2.. => {}
        }
        sink.push(AssistantMessageEvent::Done {
          reason: DoneReason::Stop,
          message: answer,
        });
        sink.end(None);
      });
      stream
    })
  };
  let fixture = Fixture::build(Answer::Row(row), Clock::Fixed);
  fixture
    .gate
    .set(BudgetLimits {
      time_ms: Some(budget_ms),
      ..BudgetLimits::default()
    })
    .unwrap();
  fixture.send(agent("look around")).await;
  let first = fixture.gate.keep().time_ms;
  fixture.send(agent("build it")).await;
  let next = fixture.gate.keep().time_ms;
  let stopped = *aborted_at.lock().unwrap();
  (first, next, stopped)
}

#[tokio::test(start_paused = true)]
async fn the_final_answers_time_follows_the_budget_and_the_longest_request() {
  let reserves = |(first, next, _): (u64, u64, Option<std::time::Duration>)| (first, next);
  assert_eq!(
    (
      kept_for_the_final_answer(180_000, 10_000).await,
      reserves(kept_for_the_final_answer(600_000, 10_000).await),
      reserves(kept_for_the_final_answer(600_000, 70_000).await),
      reserves(kept_for_the_final_answer(60_000, 10_000).await).0,
    ),
    (
      (45_000, 20_000, Some(std::time::Duration::from_secs(160))),
      (120_000, 20_000),
      (120_000, 120_000),
      20_000,
    )
  );
}

async fn stopped_at_the_deadline(
  streamed: bool,
  late_ms: u64,
  budget_ms: u64,
) -> (
  Vec<AssistantContentBlock>,
  Option<BudgetReport>,
  Option<String>,
) {
  let _clock = MOVING_CLOCK_OWNER.lock().await;
  MOVING_MS.store(NOW_MS, Ordering::SeqCst);
  let calls = Arc::new(AtomicUsize::new(0));
  let notice = Arc::new(Mutex::new(None));
  let row: StreamSimpleFn = {
    let notice = Arc::clone(&notice);
    Arc::new(move |_model, context, options: SimpleStreamOptions| {
      let stream = AssistantMessageEventStream::new();
      let sink = stream.clone();
      let mut live = AssistantMessage {
        content: Vec::new(),
        ..message("", Usage::default())
      };
      if calls.fetch_add(1, Ordering::SeqCst) == 0 {
        let signal = options
          .stream
          .request
          .signal
          .expect("the gate's stop signal");
        tokio::spawn(async move {
          let started = tokio::time::Instant::now();
          sink.push_partial(&live, |partial| AssistantMessageEvent::Start { partial });
          if streamed {
            live.content.push(faux_text("Running"));
            sink.push_partial(&live, |partial| AssistantMessageEvent::TextStart {
              content_index: 0,
              partial,
            });
          }
          signal.cancelled().await;
          // The ledger's clock moves with the stop.
          let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap();
          MOVING_MS.fetch_add(elapsed + late_ms, Ordering::SeqCst);
          sink.push(AssistantMessageEvent::Error {
            reason: ErrorReason::Aborted,
            error: AssistantMessage {
              stop_reason: StopReason::Aborted,
              ..live
            },
          });
          sink.end(None);
        });
      } else {
        *notice.lock().unwrap() = context.messages().last().and_then(|last| match last {
          Message::User(UserMessage {
            content: UserContent::Text(text),
            ..
          }) => Some(text.clone()),
          Message::User(_)
          | Message::System(_)
          | Message::Assistant(_)
          | Message::ToolResult(_) => None,
        });
        let answer = message("wrapped up", Usage::default());
        sink.push(AssistantMessageEvent::Start {
          partial: Partial::new(answer.clone()),
        });
        sink.push(AssistantMessageEvent::Done {
          reason: DoneReason::Stop,
          message: answer,
        });
        sink.end(None);
      }
      stream
    })
  };
  let fixture = Fixture::build(Answer::Row(row), Clock::Moving);
  fixture
    .gate
    .set(BudgetLimits {
      time_ms: Some(budget_ms),
      ..BudgetLimits::default()
    })
    .unwrap();
  let reply = fixture.send(agent("build it")).await;
  let notice = notice.lock().unwrap().clone();
  (reply.content, fixture.gate.report(), notice)
}

#[tokio::test(start_paused = true)]
async fn a_work_turn_stopped_at_the_deadline_leaves_the_agent_wrapping_up() {
  let limits = BudgetLimits {
    time_ms: Some(180_000),
    ..BudgetLimits::default()
  };
  let wrapping_up = BudgetReport {
    free: BudgetAmounts {
      time_ms: 45_000,
      ..BudgetAmounts::default()
    },
    spent: BudgetAmounts {
      requests: 2,
      ..BudgetAmounts::default()
    },
    phase: BudgetPhase::WrapUp,
    short: Some(BudgetDimension::Time),
    deadline_ms: Some(NOW_MS + 180_000),
    ..report(limits)
  };
  let notice = "[budget] The time budget of this task is used up for work: 45s left, too little for another step beside the final answer. Tools are no longer available. Give your final answer now: what is done, what is left, and that the time limit ended the work. At most 2048 output tokens.";
  assert_eq!(
    (
      stopped_at_the_deadline(false, 0, 180_000).await,
      stopped_at_the_deadline(true, 0, 180_000).await,
    ),
    (
      (
        vec![faux_text("wrapped up")],
        Some(wrapping_up.clone()),
        Some(notice.to_owned()),
      ),
      (
        vec![faux_text("Running"), faux_text("wrapped up")],
        Some(wrapping_up),
        Some(notice.to_owned()),
      ),
    )
  );
}

#[tokio::test(start_paused = true)]
async fn a_final_answer_after_a_late_stop_runs_for_what_is_left_of_the_reserve() {
  let (content, report, _) = stopped_at_the_deadline(false, 50, 60_000).await;
  assert_eq!(
    (
      content,
      report.map(|report| (report.phase, report.short, report.free.time_ms)),
    ),
    (
      vec![faux_text("wrapped up")],
      Some((BudgetPhase::WrapUp, Some(BudgetDimension::Time), 19_950)),
    ),
  );
}

fn block_of(event: &AssistantMessageEvent) -> Option<usize> {
  match event {
    AssistantMessageEvent::TextStart { content_index, .. }
    | AssistantMessageEvent::TextDelta { content_index, .. }
    | AssistantMessageEvent::TextEnd { content_index, .. }
    | AssistantMessageEvent::ThinkingStart { content_index, .. }
    | AssistantMessageEvent::ThinkingDelta { content_index, .. }
    | AssistantMessageEvent::ThinkingEnd { content_index, .. }
    | AssistantMessageEvent::ToolCallStart { content_index, .. }
    | AssistantMessageEvent::ToolCallDelta { content_index, .. }
    | AssistantMessageEvent::ToolCallEnd { content_index, .. } => Some(*content_index),
    AssistantMessageEvent::Start { .. }
    | AssistantMessageEvent::PromptProgress { .. }
    | AssistantMessageEvent::Done { .. }
    | AssistantMessageEvent::Error { .. } => None,
  }
}

#[tokio::test(start_paused = true)]
async fn a_work_turn_stopped_after_it_streamed_gives_the_final_answer_after_it() {
  let calls = Arc::new(AtomicUsize::new(0));
  let received = Arc::new(Mutex::new(Vec::new()));
  let call = faux_tool_call("probe", serde_json::Map::new(), Some("call-1".to_owned()));
  let row: StreamSimpleFn = {
    let received = Arc::clone(&received);
    let call = call.clone();
    Arc::new(move |_model, context, options: SimpleStreamOptions| {
      received.lock().unwrap().push(Received {
        max_tokens: options.stream.max_tokens,
        tool_choice: options.tool_choice.clone(),
        last: context.messages().last().and_then(|last| match last {
          Message::User(UserMessage {
            content: UserContent::Text(text),
            ..
          }) => Some(text.clone()),
          Message::User(_)
          | Message::System(_)
          | Message::Assistant(_)
          | Message::ToolResult(_) => None,
        }),
      });
      let stream = AssistantMessageEventStream::new();
      let sink = stream.clone();
      let mut live = AssistantMessage {
        content: Vec::new(),
        ..message("", Usage::default())
      };
      if calls.fetch_add(1, Ordering::SeqCst) == 0 {
        // The work turn: it streams, then waits until stopped.
        let signal = options
          .stream
          .request
          .signal
          .expect("the gate's stop signal");
        let AssistantContentBlock::ToolCall(tool_call) = call.clone() else {
          panic!("a tool call");
        };
        let call = call.clone();
        tokio::spawn(async move {
          sink.push_partial(&live, |partial| AssistantMessageEvent::Start { partial });
          live.content.push(faux_thinking(""));
          sink.push_partial(&live, |partial| AssistantMessageEvent::ThinkingStart {
            content_index: 0,
            partial,
          });
          live.content[0] = faux_thinking("Plan the build.");
          sink.push_partial(&live, |partial| AssistantMessageEvent::ThinkingDelta {
            content_index: 0,
            delta: "Plan the build.".to_owned(),
            partial,
          });
          sink.push_partial(&live, |partial| AssistantMessageEvent::ThinkingEnd {
            content_index: 0,
            content: "Plan the build.".to_owned(),
            partial,
          });
          live.content.push(call);
          sink.push_partial(&live, |partial| AssistantMessageEvent::ToolCallStart {
            content_index: 1,
            partial,
          });
          sink.push_partial(&live, |partial| AssistantMessageEvent::ToolCallEnd {
            content_index: 1,
            tool_call,
            partial,
          });
          live.content.push(faux_text(""));
          sink.push_partial(&live, |partial| AssistantMessageEvent::TextStart {
            content_index: 2,
            partial,
          });
          live.content[2] = faux_text("Running the probe");
          sink.push_partial(&live, |partial| AssistantMessageEvent::TextDelta {
            content_index: 2,
            delta: "Running the probe".to_owned(),
            partial,
          });
          signal.cancelled().await;
          sink.push(AssistantMessageEvent::Error {
            reason: ErrorReason::Aborted,
            error: AssistantMessage {
              stop_reason: StopReason::Aborted,
              ..live
            },
          });
          sink.end(None);
        });
      } else {
        sink.push_partial(&live, |partial| AssistantMessageEvent::Start { partial });
        live.content.push(faux_text(""));
        sink.push_partial(&live, |partial| AssistantMessageEvent::TextStart {
          content_index: 0,
          partial,
        });
        live.content[0] = faux_text("wrapped up");
        sink.push_partial(&live, |partial| AssistantMessageEvent::TextDelta {
          content_index: 0,
          delta: "wrapped up".to_owned(),
          partial,
        });
        sink.push_partial(&live, |partial| AssistantMessageEvent::TextEnd {
          content_index: 0,
          content: "wrapped up".to_owned(),
          partial,
        });
        sink.push(AssistantMessageEvent::Done {
          reason: DoneReason::Stop,
          message: live,
        });
        sink.end(None);
      }
      stream
    })
  };
  let fixture = Fixture::build(Answer::Row(row), Clock::Fixed);
  fixture
    .gate
    .set(BudgetLimits {
      time_ms: Some(180_000),
      ..BudgetLimits::default()
    })
    .unwrap();
  let events: Vec<AssistantMessageEvent> = fixture
    .models
    .stream_simple(
      &fixture.faux.get_model(),
      agent("build it"),
      ModelsSimpleStreamOptions::from(SimpleStreamOptions::default()),
    )
    .events()
    .collect()
    .await;
  // The consumer's frames replay into one message: one start, every
  // block where its events say.
  let mut encoder = AssistantMessageFrameEncoder::new();
  let frames: Vec<_> = events
    .iter()
    .filter_map(|event| encoder.encode(event).unwrap())
    .collect();
  let shown = reduce_assistant_message_frames(&frames)
    .unwrap()
    .map(|message| message.content);
  let answer = match events.last() {
    Some(AssistantMessageEvent::Done { message, .. }) => Some(message.content.clone()),
    Some(_) | None => None,
  };
  let notice = "[budget] The time budget of this task is used up for work: 3m 0s left, too little for another step beside the final answer. Tools are no longer available. Give your final answer now: what is done, what is left, and that the time limit ended the work. At most 2048 output tokens.";
  let received = received.lock().unwrap().clone();
  assert_eq!(
    (
      events
        .iter()
        .map(|event| (event.type_name(), block_of(event)))
        .collect::<Vec<_>>(),
      shown,
      answer,
      received.len(),
      received.last().cloned(),
    ),
    (
      vec![
        ("start", None),
        ("thinking_start", Some(0)),
        ("thinking_delta", Some(0)),
        ("thinking_end", Some(0)),
        ("toolcall_start", Some(1)),
        ("toolcall_end", Some(1)),
        ("text_start", Some(2)),
        ("text_delta", Some(2)),
        // Closed at the stop.
        ("text_end", Some(2)),
        // The final answer, after what streamed.
        ("text_start", Some(3)),
        ("text_delta", Some(3)),
        ("text_end", Some(3)),
        ("done", None),
      ],
      Some(vec![
        faux_thinking("Plan the build."),
        call,
        faux_text("Running the probe"),
        faux_text("wrapped up"),
      ]),
      // No tool call: none of the cut turn runs.
      Some(vec![
        faux_thinking("Plan the build."),
        faux_text("Running the probe"),
        faux_text("wrapped up"),
      ]),
      2,
      Some(Received {
        max_tokens: Some(2_048),
        tool_choice: Some(ToolChoice::None),
        last: Some(notice.to_owned()),
      }),
    )
  );
}

#[tokio::test]
async fn a_refused_request_is_typed_and_never_retried() {
  let fixture = Fixture::new();
  fixture.gate.set(tokens(9_000)).unwrap();
  let refused = fixture.request(long_chat()).await;
  assert_eq!(
    (
      refused
        .diagnostics
        .clone()
        .unwrap_or_default()
        .into_iter()
        .map(|diagnostic| diagnostic.kind)
        .collect::<Vec<_>>(),
      is_retryable_assistant_error(&refused),
      is_context_overflow(&refused, None),
      fixture.faux.state().call_count,
    ),
    (
      vec![DiagnosticKind::parse(BUDGET_REFUSAL_DIAGNOSTIC)],
      false,
      false,
      0,
    )
  );
}

#[tokio::test]
async fn a_shared_child_cannot_take_its_parents_final_answer_reserve() {
  let fixture = Fixture::new();
  fixture.gate.set(tokens(9_000)).unwrap();
  // The parent's last turn kept 8000 tokens for its final answer.
  let parent = fixture.gate.ledger();
  let parent_keep = BudgetAmounts {
    tokens: 8_000,
    ..BudgetAmounts::default()
  };
  let Reserved::Granted { reservation, .. } = parent
    .reserve(
      "session",
      Use::Work,
      "model:turn",
      parent_keep,
      BudgetAmounts::default(),
      &[BudgetAmounts {
        tokens: 1,
        ..BudgetAmounts::default()
      }],
      REQUEST_MIN_MS,
    )
    .unwrap()
  else {
    panic!("the parent's turn fits");
  };
  parent
    .settle(reservation.id, BudgetAmounts::default())
    .unwrap();
  let agent_dir = fixture.agent_dir();
  let child = BudgetGate::open(&agent_dir, "child", Some("session"));
  let models = create_models(CreateModelsOptions::default());
  models.set_provider(fixture.faux.provider.clone());
  wrap_models_with_budget(&models, &child);
  let context = chat("summarize");
  // The smallest offer of the child's request: its input and the floor
  // cap.
  let smallest = fixture.input_tokens(&context) + 1_024;
  let reply = models
    .complete_simple(
      &fixture.faux.get_model(),
      context,
      ModelsSimpleStreamOptions::from(SimpleStreamOptions::default()),
    )
    .await;
  assert_eq!(
    (
      reply.error_message,
      smallest <= 9_000,
      fixture.faux.state().call_count,
    ),
    (
      Some("Budget exhausted (tokens): the request was not sent.".to_owned()),
      true,
      0,
    )
  );
}

#[tokio::test]
async fn a_deferred_response_settles_when_its_fetch_ends() {
  let handle = DeferredHandle {
    provider: "faux".to_owned(),
    model_id: "faux-1".to_owned(),
    api: "faux".to_owned(),
    id: "job-1".to_owned(),
    expires_at: None,
    poll_after_ms: None,
    data: None,
  };
  let deferred = handle.clone();
  let row = scripted(move || {
    vec![AssistantMessageEvent::Done {
      reason: DoneReason::Deferred,
      message: AssistantMessage {
        stop_reason: StopReason::Deferred,
        deferred: Some(deferred.clone()),
        ..message("", Usage::default())
      },
    }]
  });
  let fetch: FetchDeferredFn = Arc::new(|_model, _handle, _options| {
    let stream = AssistantMessageEventStream::new();
    stream.push(AssistantMessageEvent::Done {
      reason: DoneReason::Stop,
      message: message(
        "done",
        Usage {
          input: 30,
          output: 70,
          ..Usage::default()
        },
      ),
    });
    stream.end(None);
    stream
  });
  let fixture = Fixture::build(Answer::Deferred(row, fetch), Clock::Real);
  let limits = tokens(100_000);
  fixture.gate.set(limits).unwrap();
  let context = chat("summarize");
  let held = fixture.input_tokens(&context) + 16_384;
  fixture.send(context).await;
  let open = fixture.gate.report();
  fixture
    .models
    .fetch_deferred(
      &fixture.faux.get_model(),
      &handle,
      DeferredFetchOptions::default().into(),
    )
    .await;
  assert_eq!(
    (open, fixture.gate.report()),
    (
      Some(BudgetReport {
        free: BudgetAmounts {
          tokens: 100_000 - held,
          ..BudgetAmounts::default()
        },
        held: BudgetAmounts {
          tokens: held,
          ..BudgetAmounts::default()
        },
        ..report(limits)
      }),
      Some(BudgetReport {
        free: BudgetAmounts {
          tokens: 100_000 - 100,
          ..BudgetAmounts::default()
        },
        spent: BudgetAmounts {
          tokens: 100,
          ..BudgetAmounts::default()
        },
        ..report(limits)
      }),
    )
  );
}

#[tokio::test]
async fn a_provider_registered_after_the_wrap_is_gated() {
  let fixture = Fixture::new();
  fixture.gate.set(tokens(9_000)).unwrap();
  let late = faux_provider(RegisterFauxProviderOptions {
    provider: Some("late".to_owned()),
    ..RegisterFauxProviderOptions::default()
  });
  fixture.models.set_provider(late.provider.clone());
  let reply = fixture
    .models
    .complete_simple(
      &late.get_model(),
      long_chat(),
      ModelsSimpleStreamOptions::from(SimpleStreamOptions::default()),
    )
    .await;
  assert_eq!(
    (reply.error_message, late.state().call_count),
    (
      Some("Budget exhausted (tokens): the request was not sent.".to_owned()),
      0
    )
  );
}

async fn worked_then_left(fixture: &Fixture, free: u64) -> u64 {
  fixture.gate.set(tokens(100_000)).unwrap();
  fixture.request(agent("look around")).await;
  let spend = BudgetAmounts {
    tokens: 90_000,
    ..BudgetAmounts::default()
  };
  let ledger = fixture.gate.ledger();
  let Reserved::Granted { reservation, .. } = ledger
    .reserve(
      "session",
      Use::Work,
      "model:turn",
      BudgetAmounts::default(),
      BudgetAmounts::default(),
      &[spend],
      REQUEST_MIN_MS,
    )
    .unwrap()
  else {
    panic!("90k of 100k tokens fit");
  };
  ledger.settle(reservation.id, spend).unwrap();
  let limit = free + fixture.gate.report().unwrap().spent.tokens;
  fixture.gate.set(tokens(limit)).unwrap();
  fixture.received.lock().unwrap().clear();
  fixture.notices.lock().unwrap().clear();
  limit
}

#[tokio::test]
async fn an_agent_turn_refused_as_work_is_sent_as_the_final_answer() {
  let fixture = Fixture::new();
  // No work cap fits 4000 tokens; a final answer of 2048 does.
  let limit = worked_then_left(&fixture, 4_000).await;
  let reply = fixture.request(agent("build it")).await;
  let notice = "[budget] The tokens budget of this task is used up for work: 4.0k tokens left, too little for another step beside the final answer. Tools are no longer available. Give your final answer now: what is done, what is left, and that the tokens limit ended the work. At most 2048 output tokens.";
  assert_eq!(
        (
            reply.error_message,
            fixture.received(),
            fixture.gate.phase(),
            fixture.notices.lock().unwrap().clone()
        ),
        (
            None,
            vec![Received {
                max_tokens: Some(2_048),
                tool_choice: Some(ToolChoice::None),
                last: Some(notice.to_owned()),
            }],
            Some(BudgetPhase::WrapUp),
            vec![
                Notice {
                    kind: NoticeKind::Set,
                    request_id: format!("budget:session:set:-:{limit}:-:-:-:-"),
                    text: "[budget] This task has a budget: 4.0k tokens. Every model request and tool call reserves its worst case before it runs: plan your work to fit. In the Python kernel (the python tool) `await budget.status()` returns what is left.".to_owned(),
                },
                Notice {
                    kind: NoticeKind::WrapUp,
                    request_id: format!("budget:session:wrap-up:-:{limit}:-:-:-:-"),
                    text: notice.to_owned(),
                },
            ]
        )
    );
}

#[tokio::test]
async fn the_gate_knows_the_final_answer_was_the_last_reply() {
  let fixture = Fixture::new();
  worked_then_left(&fixture, 4_000).await;
  let before = fixture.gate.final_answer_delivered();
  fixture.request(agent("build it")).await;
  let answered = fixture.gate.final_answer_delivered();
  fixture
    .gate
    .add(BudgetAmounts {
      tokens: 100_000,
      ..BudgetAmounts::default()
    })
    .unwrap();
  fixture.request(agent("build it")).await;
  assert_eq!(
    (before, answered, fixture.gate.final_answer_delivered()),
    (false, true, false)
  );
}

#[tokio::test]
async fn an_exhausted_budget_sends_nothing_until_budget_is_added() {
  let fixture = Fixture::new();
  worked_then_left(&fixture, 100).await;
  let calls = fixture.faux.state().call_count;
  let refused = fixture.request(agent("build it")).await;
  assert_eq!(
    (
      refused.error_message,
      fixture.faux.state().call_count - calls,
      fixture.gate.phase()
    ),
    (
      Some("Budget exhausted (tokens): the request was not sent.".to_owned()),
      0,
      Some(BudgetPhase::Exhausted)
    )
  );

  fixture
    .gate
    .add(BudgetAmounts {
      tokens: 100_000,
      ..BudgetAmounts::default()
    })
    .unwrap();
  let sent = fixture.request(agent("build it")).await;
  assert_eq!(
    (sent.error_message, fixture.received(), fixture.gate.phase()),
    (
      None,
      vec![Received {
        max_tokens: Some(16_384),
        tool_choice: None,
        last: Some("build it".to_owned()),
      }],
      Some(BudgetPhase::Working)
    )
  );
}

#[tokio::test]
async fn a_hold_that_fills_what_is_free_does_not_make_the_budget_run_low() {
  let fixture = Fixture::new();
  // The largest cap fits (2 * input + 16384 + 7168 tokens), and another
  // request of its size, started when it ends, would not.
  fixture.gate.set(tokens(30_000)).unwrap();
  fixture.request(agent("build it")).await;
  fixture.request(agent("build it")).await;
  assert_eq!(
    (
      fixture
        .received()
        .iter()
        .map(|received| received.max_tokens)
        .collect::<Vec<_>>(),
      fixture.told()
    ),
    (
      vec![Some(16_384), Some(16_384)],
      vec![(
        NoticeKind::Set,
        "budget:session:set:-:30000:-:-:-:-".to_owned()
      )]
    )
  );
}

#[tokio::test]
async fn the_budget_runs_low_once_two_steps_of_the_largest_spend_no_longer_fit() {
  let row = scripted(|| {
    vec![AssistantMessageEvent::Done {
      reason: DoneReason::Stop,
      message: message(
        "done",
        Usage {
          input: 250,
          output: 3_000,
          ..Usage::default()
        },
      ),
    }]
  });
  let fixture = Fixture::build(Answer::Row(row), Clock::Real);
  fixture.gate.set(tokens(20_000)).unwrap();
  let set = (
    NoticeKind::Set,
    "budget:session:set:-:20000:-:-:-:-".to_owned(),
  );
  let low = (
    NoticeKind::Low,
    "budget:session:low:-:20000:-:-:-:-".to_owned(),
  );
  let mut told = Vec::new();
  for _ in 0..4 {
    fixture.send(agent("build it")).await;
    told.push(fixture.told());
  }
  let texts: Vec<String> = fixture
    .notices
    .lock()
    .unwrap()
    .iter()
    .map(|notice| notice.text.clone())
    .collect();
  // The grant of the third request finds the budget low; the fourth
  // request is the next one, which reads it.
  assert_eq!(
    told,
    vec![
      vec![set.clone()],
      vec![set.clone()],
      vec![set.clone()],
      vec![set, low],
    ]
  );
  // 20000 tokens less two steps of 3250 spent; the request in flight
  // holds the rest of what it may spend
  assert!(
    texts[1].starts_with("[budget] Low: 13.5k tokens left, of which the final answer keeps 7."),
    "{texts:?}"
  );
}

#[tokio::test]
async fn the_budget_runs_low_before_work_is_refused_when_a_hold_is_larger_than_a_step() {
  let row = scripted(|| {
    vec![AssistantMessageEvent::Done {
      reason: DoneReason::Stop,
      message: message(
        "done",
        Usage {
          input: 250,
          output: 50,
          ..Usage::default()
        },
      ),
    }]
  });
  let fixture = Fixture::build(Answer::Row(row), Clock::Real);
  fixture.gate.set(tokens(20_000)).unwrap();
  let mut low_before_refusal = None;
  for _ in 0..200 {
    // What the budget's extension writes before the request.
    fixture.deliver_due();
    let low = fixture
      .told()
      .iter()
      .any(|(kind, _)| *kind == NoticeKind::Low);
    fixture.send(agent("build it")).await;
    if fixture.gate.phase() != Some(BudgetPhase::Working) {
      low_before_refusal = Some(low);
      break;
    }
  }
  assert_eq!(low_before_refusal, Some(true));
}

fn tiered_cost() -> ModelCost {
  ModelCost {
    input: 0.1,
    output: 0.5,
    cache_read: 0.01,
    cache_write: 0.125,
    tiers: Some(vec![ModelCostTier {
      input: 0.5,
      output: 2.5,
      cache_read: 0.05,
      cache_write: 0.625,
      input_tokens_above: 100_000,
    }]),
  }
}

#[tokio::test]
async fn a_small_cost_budget_funds_work_below_the_long_context_tier() {
  let fixture = Fixture::priced(tiered_cost());
  let limits = BudgetLimits {
    cost_micros: Some(20_000),
    ..BudgetLimits::default()
  };
  fixture.gate.set(limits).unwrap();
  let task = "fix the module ".repeat(3_000);
  fixture.request(agent(&task)).await;
  assert_eq!(
    (fixture.received(), fixture.gate.phase()),
    (
      vec![Received {
        max_tokens: Some(16_384),
        tool_choice: None,
        last: Some(task),
      }],
      Some(BudgetPhase::Working)
    )
  );
}

#[tokio::test]
async fn a_session_without_a_budget_passes_requests_and_tool_calls_through() {
  let fixture = Fixture::new();
  fixture.request(agent("build it")).await;
  let ran = fixture
    .gate
    .gated_call("tool:probe".to_owned(), BACKGROUND_CONTEXT.clone(), |_cx| {
      std::future::ready(7)
    })
    .await;
  assert_eq!(
    (
      fixture.received(),
      ran,
      fixture.gate.report(),
      fixture.gate.funds_turn(),
      fixture.told()
    ),
    (
      vec![Received {
        max_tokens: None,
        tool_choice: None,
        last: Some("build it".to_owned()),
      }],
      ToolOutcome::Ran(7),
      None,
      true,
      Vec::new()
    )
  );
}

#[tokio::test]
async fn a_budget_with_no_tool_call_left_funds_no_further_turn() {
  let fixture = Fixture::new();
  fixture
    .gate
    .set(BudgetLimits {
      tool_calls: Some(1),
      ..BudgetLimits::default()
    })
    .unwrap();
  let before = fixture.gate.funds_turn();
  fixture.request(agent("build it")).await;
  let ran = fixture
    .gate
    .gated_call("tool:probe".to_owned(), BACKGROUND_CONTEXT.clone(), |_cx| {
      std::future::ready(7)
    })
    .await;
  assert_eq!(
    (before, ran, fixture.gate.phase(), fixture.gate.funds_turn()),
    (true, ToolOutcome::Ran(7), Some(BudgetPhase::Working), false)
  );
}

#[tokio::test]
async fn a_budget_with_only_the_final_answer_request_left_funds_no_further_turn() {
  let fixture = Fixture::new();
  fixture
    .gate
    .set(BudgetLimits {
      requests: Some(2),
      ..BudgetLimits::default()
    })
    .unwrap();
  let before = fixture.gate.funds_turn();
  fixture.request(agent("build it")).await;
  assert_eq!(
    (before, fixture.gate.phase(), fixture.gate.funds_turn()),
    (true, Some(BudgetPhase::Working), false)
  );
}

#[tokio::test]
async fn a_budget_without_tokens_for_the_next_turn_funds_no_further_turn() {
  let fixture = Fixture::new();
  let context = agent("build it");
  let input = fixture.input_tokens(&context);
  fixture.gate.set(tokens(2 * input + 1_024 + 7_168)).unwrap();
  let before = fixture.gate.funds_turn();
  fixture.request(context).await;
  assert_eq!(
    (
      before,
      fixture.received(),
      fixture.gate.phase(),
      fixture.gate.funds_turn()
    ),
    (
      true,
      vec![Received {
        max_tokens: Some(1_024),
        tool_choice: None,
        last: Some("build it".to_owned()),
      }],
      Some(BudgetPhase::Working),
      false
    )
  );
}

#[tokio::test]
async fn a_budget_without_time_for_a_request_funds_no_turn() {
  let _clock = MOVING_CLOCK_OWNER.lock().await;
  MOVING_MS.store(NOW_MS, Ordering::SeqCst);
  let fixture = Fixture::build(Answer::Faux, Clock::Moving);
  fixture
    .gate
    .set(BudgetLimits {
      time_ms: Some(60_000),
      ..BudgetLimits::default()
    })
    .unwrap();
  MOVING_MS.fetch_add(40_000, Ordering::SeqCst);
  let short = (fixture.gate.phase(), fixture.gate.funds_turn());
  fixture
    .gate
    .add(BudgetAmounts {
      time_ms: 180_000,
      ..BudgetAmounts::default()
    })
    .unwrap();
  assert_eq!(
    (short, fixture.gate.funds_turn()),
    ((Some(BudgetPhase::Working), false), true)
  );
}

#[tokio::test(start_paused = true)]
async fn a_tool_call_is_stopped_at_its_granted_time() {
  let _clock = MOVING_CLOCK_OWNER.lock().await;
  MOVING_MS.store(NOW_MS, Ordering::SeqCst);
  let fixture = Fixture::build(Answer::Faux, Clock::Moving);
  fixture
    .gate
    .set(BudgetLimits {
      time_ms: Some(60_000),
      ..BudgetLimits::default()
    })
    .unwrap();
  MOVING_MS.fetch_add(40_000, Ordering::SeqCst);
  let stopped_at = Arc::new(Mutex::new(None));
  let seen = Arc::clone(&stopped_at);
  let outcome = fixture
    .gate
    .gated_call(
      "tool:probe".to_owned(),
      BACKGROUND_CONTEXT.clone(),
      move |cx| async move {
        let started = tokio::time::Instant::now();
        cx.abort_signal()
          .expect("the gate's cancellable context")
          .cancelled()
          .await;
        *seen.lock().unwrap() = Some(started.elapsed());
      },
    )
    .await;
  assert_eq!(
    (outcome, *stopped_at.lock().unwrap()),
    (
      ToolOutcome::Refused(notices::TOOL_STOPPED.to_owned()),
      Some(std::time::Duration::from_secs(20))
    )
  );
}

#[tokio::test(start_paused = true)]
async fn a_tool_call_past_the_blocking_budget_runs_while_the_deadline_leaves_it_time() {
  let fixture = Fixture::build(Answer::Faux, Clock::Fixed);
  fixture
    .gate
    .set(BudgetLimits {
      time_ms: Some(180_000),
      ..BudgetLimits::default()
    })
    .unwrap();
  let outcome = fixture
    .gate
    .gated_call(
      "tool:python".to_owned(),
      BACKGROUND_CONTEXT.clone(),
      |_cx| async {
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        "waited"
      },
    )
    .await;
  assert_eq!(outcome, ToolOutcome::Ran("waited"));
}

#[tokio::test]
async fn a_tool_call_past_the_limit_does_not_run() {
  let fixture = Fixture::new();
  let limits = BudgetLimits {
    tool_calls: Some(1),
    ..BudgetLimits::default()
  };
  fixture.gate.set(limits).unwrap();
  let runs = Arc::new(AtomicUsize::new(0));
  let call = || {
    let runs = Arc::clone(&runs);
    fixture.gate.gated_call(
      "tool:probe".to_owned(),
      BACKGROUND_CONTEXT.clone(),
      move |_cx| std::future::ready(runs.fetch_add(1, Ordering::SeqCst)),
    )
  };
  let first = call().await;
  let settled = fixture.gate.report();
  let second = call().await;
  let one_call = BudgetAmounts {
    tool_calls: 1,
    ..BudgetAmounts::default()
  };
  assert_eq!(
    (
      first,
      settled,
      second,
      runs.load(Ordering::SeqCst),
      fixture.gate.report()
    ),
    (
      ToolOutcome::Ran(0),
      Some(BudgetReport {
        spent: one_call,
        ..report(limits)
      }),
      ToolOutcome::Refused(
        "Budget exhausted (tool calls): this tool call was not run. Give your final answer now."
          .to_owned()
      ),
      1,
      Some(BudgetReport {
        spent: one_call,
        phase: BudgetPhase::WrapUp,
        short: Some(BudgetDimension::ToolCalls),
        ..report(limits)
      })
    )
  );
}

mod offers;
