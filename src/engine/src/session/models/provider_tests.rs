use super::super::stores::AuthJsonCredentialStore;
use super::*;
use crate::resources::LoadedResources;
use crate::session::deps::{ResolvedServices, SessionConfig, SessionStorage};
use crate::session::EukheSettings;
use eukhe_ai::models::{
  create_models as create_pi_models, CreateModelsOptions, ModelsSimpleStreamOptions,
};
use eukhe_ai::providers::faux::{
  faux_assistant_message, faux_provider, FauxAssistantMessageOptions, FauxModelDefinition,
  FauxProviderHandle, FauxResponseStep, RegisterFauxProviderOptions,
};
use eukhe_types::pi_ai::{
  Context as PiContext, DoneReason, ImageContent, JsonObject, Modality, ProviderId, StopReason,
  TextContent, Usage, UserMessage,
};
use futures::StreamExt;

struct Fixture {
  dir: tempfile::TempDir,
  models: Models,
  runtime: Arc<ProviderRuntime>,
  faux_a: FauxProviderHandle,
  faux_b: FauxProviderHandle,
}

fn faux_model(provider: &str, model: FauxModelDefinition) -> FauxProviderHandle {
  faux_provider(RegisterFauxProviderOptions {
    provider: Some(provider.to_owned()),
    models: Some(vec![model]),
    ..RegisterFauxProviderOptions::default()
  })
}

fn fixture_with(text_only: bool, second_model_id: &str) -> Fixture {
  fixture_set(text_only, second_model_id, &serde_json::json!({}))
}

fn fixture_set(text_only: bool, second_model_id: &str, settings: &serde_json::Value) -> Fixture {
  fixture_wired(
    text_only,
    faux_model("faux-b", FauxModelDefinition::new(second_model_id)),
    settings,
    None,
  )
}

fn fixture_second(
  second_provider: &str,
  second_model_id: &str,
  settings: &serde_json::Value,
) -> Fixture {
  fixture_wired(
    /*text_only*/ false,
    faux_model(second_provider, FauxModelDefinition::new(second_model_id)),
    settings,
    None,
  )
}

fn fixture_wired(
  text_only: bool,
  faux_b: FauxProviderHandle,
  settings: &serde_json::Value,
  cron: Option<crate::orchestration::cron::rlm_heartbeat::KernelCronWiring>,
) -> Fixture {
  let dir = tempfile::tempdir().expect("tempdir");
  let agent_dir = dir.path().join("agent");
  let cwd = dir.path().join("cwd");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  std::fs::create_dir_all(&cwd).expect("cwd");
  std::fs::write(agent_dir.join("settings.json"), settings.to_string()).expect("settings.json");
  let mut definition = FauxModelDefinition::new("shared-1");
  if text_only {
    definition.input = Some(vec![Modality::Text]);
  }
  let faux_a = faux_model("faux-a", definition);
  let accounts = Arc::new(AccountBook::new(
    agent_dir.join(crate::providers::auth::AUTH_FILE_NAME),
  ));
  let models = create_pi_models(CreateModelsOptions {
    credentials: Some(Arc::new(AuthJsonCredentialStore::new(Arc::clone(
      &accounts,
    )))),
    ..CreateModelsOptions::default()
  });
  models.set_provider(faux_a.provider.clone());
  models.set_provider(faux_b.provider.clone());
  let settings = Arc::new(EukheSettings::new(&cwd, &agent_dir));
  let mut config = SessionConfig::new(&agent_dir, &cwd, "session-test", SessionStorage::Memory);
  config.cron = cron;
  let deps = Arc::new(HostDeps::new(
    &config,
    ResolvedServices {
      storage_dir: None,
      budget: crate::budget::BudgetGate::open(&agent_dir, "session-test", None).unwrap(),
      settings,
      models: models.clone(),
      resources: Arc::new(LoadedResources::default()),
      generic_mcp_servers: Vec::new(),
      mcp: Arc::new(Mutex::new(crate::providers::mcp::McpManager::new(
        crate::providers::mcp::McpManagerOptions {
          auth_storage: crate::providers::auth::AuthStorage::create(&agent_dir),
          get_user_servers: Box::new(|| None),
          agent_dir: None,
          get_catalog_sources: None,
          probe_override: None,
        },
      ))),
      python_skills: Vec::new(),
      semantic_edges: Arc::new(
        crate::session::observe::semantic_edges::SemanticEdgeRecorder::open(
          crate::session::observe::semantic_edges::SemanticEdgeIdentity {
            session_id: "session-test".to_owned(),
            ledger_path: None,
            parent_session_id: None,
            spawned_by_request_id: None,
          },
        ),
      ),
      kernel_unavailable: None,
    },
  ));
  let runtime = ProviderRuntime::install(&models, &deps, accounts);
  Fixture {
    dir,
    models,
    runtime,
    faux_a,
    faux_b,
  }
}

#[tokio::test]
async fn public_models_consumer_lifetime_crosses_runtime_privacy_and_admission() {
  tokio::time::timeout(std::time::Duration::from_secs(1), async {
    use crate::session::admission::{
      AdmissionHandle, AdmissionRegistry, AdmissionRequest, LocalAdmission, QueuedNotice,
    };
    use crate::session::admission_gate::{wrap_models_with_admission, AdmissionGate};
    use crate::session::observe::semantic_edges::{
      wrap_stream_fn, SemanticEdgeIdentity, SemanticEdgeRecorder,
    };

    let fixture = fixture_set(
      false,
      "shared-1",
      &serde_json::json!({
        "providerMaxInFlight": { "faux-a": 1 },
        "providerMaxQueued": 0,
      }),
    );
    let models = create_pi_models(CreateModelsOptions::default());
    let (started, mut requests) = tokio::sync::mpsc::channel(1);
    let mut provider = fixture.faux_a.provider.clone();
    provider.stream = Arc::new(move |_, _, options| {
      let stream = AssistantMessageEventStream::new();
      started
        .try_send((options.stream.request.signal.unwrap(), stream.clone()))
        .expect("one provider start is observed at a time");
      stream
    });
    models.set_provider(provider);
    let settings = Arc::clone(&fixture.runtime.inner.deps.settings);
    let limits = Arc::clone(&settings);
    let admission = AdmissionHandle::new(Arc::new(LocalAdmission::new(
      Arc::new(AdmissionRegistry::default()),
      move || limits.manager().get_admission_limits(),
    )));
    let held = admission
      .acquire(AdmissionRequest {
        provider_id: "faux-a".to_owned(),
        priority: eukhe_types::daemon::AdmissionPriority::Interactive,
        on_queued: QueuedNotice::new(|| {}),
      })
      .await
      .unwrap();
    let (states, mut state) = tokio::sync::watch::channel(None);
    let on_state: crate::session::admission_gate::AdmissionStateSink = Arc::new(move |current| {
      let _ = states.send_replace(current);
    });
    wrap_models_with_admission(
      &models,
      &AdmissionGate::new(admission, settings, Some(on_state)),
      &fixture.runtime.inner.deps.budget,
    );
    let mut provider = (*models.get_provider("faux-a").unwrap()).clone();
    provider.stream = wrapped_stream(
      &fixture.runtime.inner,
      provider.stream,
      |options| &mut options.stream.request,
      |_| false,
      false,
    );
    let restore = eukhe_ai::privacy::TokenMap::default();
    let inner = provider.stream;
    provider.stream = Arc::new(move |model, context, options| {
      restore.restore_stream(inner(model, context, options))
    });
    let recorder = Arc::new(SemanticEdgeRecorder::open(SemanticEdgeIdentity {
      session_id: "lifetime".to_owned(),
      ledger_path: None,
      parent_session_id: None,
      spawned_by_request_id: None,
    }));
    provider.stream = wrap_stream_fn(recorder, provider.stream);
    models.set_provider(provider);
    let model = fixture.faux_a.get_model();
    let request = || {
      models.stream(
        &model,
        PiContext {
          messages: Vec::new(),
          ..Default::default()
        },
        ProviderStreamOptions::default().into(),
      )
    };
    let first = request();
    let events = first.events();
    drop(first);
    drop(
      state
        .wait_for(|current| {
          *current == Some(eukhe_types::daemon::agent_roster::ModelAdmission::Queued)
        })
        .await
        .unwrap(),
    );
    assert!(matches!(
      requests.try_recv(),
      Err(tokio::sync::mpsc::error::TryRecvError::Empty)
    ));
    assert_eq!(fixture.runtime.model_moves(), Vec::<ModelMove>::new());
    assert_eq!(
      fixture.runtime.account_switches(),
      Vec::<AccountSwitch>::new()
    );
    drop(held);
    let (aborted, _parked) = requests.recv().await.unwrap();
    let next = request();
    let remaining = next.clone();
    drop(next);
    drop(events);
    aborted.cancelled().await;
    let (signal, sink) = requests.recv().await.unwrap();
    assert!(
      !signal.aborted(),
      "the remaining clone still owns the second request"
    );
    sink.push(AssistantMessageEvent::Done {
      reason: DoneReason::Stop,
      message: faux_assistant_message("second", FauxAssistantMessageOptions::default()),
    });
    assert_eq!(remaining.into_result().await.stop_reason, StopReason::Stop);
    let result = request().into_result();
    let (signal, sink) = requests.recv().await.unwrap();
    assert!(
      !signal.aborted(),
      "an unpolled result future retains its request"
    );
    sink.end(Some(faux_assistant_message(
      "result-only",
      FauxAssistantMessageOptions::default(),
    )));
    assert_eq!(result.await.stop_reason, StopReason::Stop);
    assert!(
      matches!(
        requests.try_recv(),
        Err(tokio::sync::mpsc::error::TryRecvError::Empty)
      ),
      "consumer cancellation must not dispatch a retry or backup"
    );
  })
  .await
  .expect("the public stream releases admission through every forwarding boundary");
}

fn fixture(text_only: bool) -> Fixture {
  fixture_with(text_only, "shared-1")
}

fn user_message(content: UserContent) -> Message {
  Message::User(UserMessage {
    content,
    timestamp: 0,
  })
}

async fn drive(models: &Models, model: &Model, messages: Vec<Message>) -> AssistantMessage {
  models
    .stream_simple(
      model,
      PiContext {
        system_prompt: None,
        messages,
        tools: None,
      },
      ModelsSimpleStreamOptions::default(),
    )
    .result()
    .await
}

fn error_step(text: &str) -> FauxResponseStep {
  let mut message = faux_assistant_message(text, FauxAssistantMessageOptions::default());
  message.stop_reason = StopReason::Error;
  message.error_message = Some(text.to_owned());
  message.into()
}

#[tokio::test]
async fn legacy_admission_saturation_never_switches_a_model_or_account() {
  let fixture = fixture_set(
    false,
    "shared-1",
    &serde_json::json!({ "model": { "backups": ["faux-b/shared-1"] } }),
  );
  let mut capacity = faux_assistant_message("", FauxAssistantMessageOptions::default());
  capacity.stop_reason = StopReason::Error;
  capacity.error_message = Some(
    "provider admission queue is full for faux-a: 0 requests already wait (providerMaxQueued)"
      .to_owned(),
  );
  capacity.diagnostics = Some(vec![eukhe_types::pi_ai::AssistantMessageDiagnostic {
    kind: eukhe_types::pi_ai::DiagnosticKind::parse(
      crate::session::admission::ADMISSION_CAPACITY_DIAGNOSTIC,
    ),
    error: None,
    details: None,
  }]);
  fixture.faux_a.set_responses(vec![capacity.into()]);
  let response = drive(&fixture.models, &fixture.faux_a.get_model(), Vec::new()).await;
  assert_eq!(response.stop_reason, StopReason::Error);
  assert!(crate::session::admission::is_admission_capacity_failure(
    &response
  ));
  assert_eq!(fixture.runtime.model_moves(), Vec::<ModelMove>::new());
  assert_eq!(
    fixture.runtime.account_switches(),
    Vec::<AccountSwitch>::new()
  );
  assert!(fixture
    .runtime
    .inner
    .backup_serving
    .lock()
    .unwrap()
    .is_empty());
  assert!(fixture
    .runtime
    .inner
    .parked_models
    .lock()
    .unwrap()
    .is_empty());
}

fn echo(seen: &Arc<Mutex<Vec<String>>>) -> FauxResponseStep {
  let seen = Arc::clone(seen);
  FauxResponseStep::factory(
    move |context: &TranscriptContext,
          _options: Option<&SimpleStreamOptions>,
          _state: &eukhe_ai::providers::faux::FauxProviderState,
          _model: &Model| {
      let text = context
        .messages()
        .iter()
        .rev()
        .find_map(|message| match message {
          Message::User(user) => match &user.content {
            UserContent::Text(text) => Some(text.clone()),
            UserContent::Blocks(blocks) => blocks.iter().find_map(|block| match block {
              UserContentBlock::Text(text) => Some(text.text.to_string()),
              UserContentBlock::Image(_) => None,
            }),
          },
          _ => None,
        })
        .unwrap_or_default();
      seen.lock().unwrap_or_else(poisoned).push(text.clone());
      Ok(faux_assistant_message(
        text,
        FauxAssistantMessageOptions::default(),
      ))
    },
  )
}

fn answer_text(message: &AssistantMessage) -> String {
  message
    .content
    .iter()
    .filter_map(|block| match block {
      eukhe_types::pi_ai::AssistantContentBlock::Text(text) => Some(text.text.as_ref()),
      eukhe_types::pi_ai::AssistantContentBlock::Thinking(_)
      | eukhe_types::pi_ai::AssistantContentBlock::ToolCall(_) => None,
    })
    .collect()
}

#[tokio::test]
async fn remote_models_receive_tokens_and_their_answers_come_back_restored() {
  let fixture = fixture_set(
    /*text_only*/ true,
    "shared-1",
    &serde_json::json!({ "privacy": { "anonymizeRemote": true, "terms": ["Ada Lovelace"] } }),
  );
  let said = |text: &str| {
    user_message(UserContent::Blocks(vec![UserContentBlock::Text(
      TextContent::new(text),
    )]))
  };
  let text = "Ada Lovelace works at /home/ada/x, mail dev@example.net, host 10.0.0.7: a::before { } and std::fmt";
  let seen: Arc<Mutex<Vec<String>>> = Arc::default();

  let mut remote = fixture.faux_a.get_model();
  remote.base_url = "https://api.anthropic.com".to_owned();
  fixture.faux_a.set_responses(vec![echo(&seen)]);
  let reply = drive(&fixture.models, &remote, vec![said(text)]).await;
  assert_eq!(
    (
      seen.lock().unwrap_or_else(poisoned).clone(),
      answer_text(&reply)
    ),
    (
      vec![
        "PERSON_1 works at /home/ada/x, mail EMAIL_1, host IP_1: a::before { } and std::fmt"
          .to_owned()
      ],
      text.to_owned()
    )
  );

  let local = fixture.faux_a.get_model();
  fixture.faux_a.set_responses(vec![echo(&seen)]);
  let reply = drive(&fixture.models, &local, vec![said(text)]).await;
  assert_eq!(
    (
      seen.lock().unwrap_or_else(poisoned)[1].clone(),
      answer_text(&reply)
    ),
    (text.to_owned(), text.to_owned())
  );
}

#[tokio::test]
async fn a_loopback_sibling_of_a_remote_primary_reads_the_raw_text() {
  let fixture = fixture_set(
    /*text_only*/ false,
    "shared-1",
    &serde_json::json!({ "privacy": { "anonymizeRemote": true, "terms": ["Ada Lovelace"] } }),
  );
  let mut remote = fixture.faux_a.get_model();
  remote.base_url = "https://api.anthropic.com".to_owned();
  fixture
    .faux_a
    .set_responses(vec![error_step("503 Service Unavailable")]);
  let seen: Arc<Mutex<Vec<String>>> = Arc::default();
  fixture.faux_b.set_responses(vec![echo(&seen)]);
  let text = "Ada Lovelace at dev@example.net";
  let reply = drive(
    &fixture.models,
    &remote,
    vec![user_message(UserContent::Text(text.to_owned()))],
  )
  .await;
  assert_eq!(
    (
      seen.lock().unwrap_or_else(poisoned).clone(),
      answer_text(&reply)
    ),
    (vec![text.to_owned()], text.to_owned())
  );
}

#[tokio::test]
async fn failover_switches_to_the_sibling_provider_and_restores_the_primary() {
  let fixture = fixture(/*text_only*/ false);
  let model = fixture.faux_a.get_model();
  fixture
    .faux_a
    .set_responses(vec![error_step("503 Service Unavailable")]);
  fixture
    .faux_b
    .set_responses(vec![FauxResponseStep::Message(Box::new(
      faux_assistant_message("backup answer", FauxAssistantMessageOptions::default()),
    ))]);
  let mut events = fixture.runtime.subscribe();
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  assert_eq!(message.stop_reason, StopReason::Stop);
  assert!(
            message
                .content
                .iter()
                .any(|block| matches!(block, eukhe_types::pi_ai::AssistantContentBlock::Text(text) if &*text.text == "backup answer")),
            "the sibling provider served the turn: {message:?}"
        );
  let start = events.try_recv().expect("the switch event");
  assert!(
    matches!(
        &start,
        ProviderWireEvent::AutoRetryStart {
            attempt: 1,
            delay_ms: 0,
            backup_model,
            ..
        } if backup_model == "faux-b/shared-1"
    ),
    "{start:?}"
  );
  let end = events.try_recv().expect("the restore event");
  assert!(
    matches!(
        &end,
        ProviderWireEvent::AutoRetryEnd {
            success: true,
            attempt: 1,
            restored_model: Some(restored),
            ..
        } if restored == "faux-a/shared-1"
    ),
    "{end:?}"
  );
}

async fn drive_launch(fixture: &Fixture, key: &str) -> AssistantMessage {
  let mut options = ModelsSimpleStreamOptions::default();
  let request = &mut options.options.stream.request;
  request.max_retries = Some(0);
  request
    .headers
    .get_or_insert_with(Default::default)
    .insert(IDEMPOTENCY_KEY_HEADER.to_owned(), Some(key.to_owned()));
  fixture
    .models
    .stream_simple(
      &fixture.faux_a.get_model(),
      PiContext {
        system_prompt: None,
        messages: vec![user_message(UserContent::Text("hello".to_owned()))],
        tools: None,
      },
      options,
    )
    .result()
    .await
}

#[tokio::test]
async fn durable_limit_without_a_response_status_never_rotates_accounts() {
  let fixture = fixture(false);
  two_faux_a_accounts(&fixture);
  fixture.faux_a.set_responses(vec![quota_step(3_600_000)]);
  let message = drive_launch(&fixture, "quota-launch").await;
  let error = message.error_message.as_deref().unwrap_or_default();
  assert!(
    error.starts_with("Provider requested a 1 h wait (3600s)") && error.ends_with("429 rate limit"),
    "{error}"
  );
  assert!(fixture.runtime.quota_park().is_some());
  assert_eq!(fixture.faux_a.state().call_count, 1);
  assert_eq!(fixture.faux_b.state().call_count, 0);
  assert_eq!(fixture.runtime.account_switches(), []);
}

#[tokio::test]
async fn durable_stream_drop_ends_the_launch_on_the_provider_that_lost_it() {
  use eukhe_ai::utils::stream_failure::{
    record_stream_failure, stream_drop_failure, OpenStreamBlock, ProviderError,
  };

  for refused in [false, true] {
    let fixture = fixture(false);
    let key = format!("launch-{refused}");
    let sends = Arc::new(Mutex::new(Vec::new()));
    let attempt = |reject| {
      let sends = Arc::clone(&sends);
      FauxResponseStep::factory(move |_, options, _, target| {
        let request = &options.unwrap().stream.request;
        let key = request
          .headers
          .as_ref()
          .and_then(|headers| headers.get(IDEMPOTENCY_KEY_HEADER))
          .and_then(Clone::clone);
        sends.lock().unwrap().push((key, request.max_retries));
        let error = if reject {
          ProviderError::from_http_status_body(429, "Too many requests", HashMap::new())
        } else {
          stream_drop_failure(OpenStreamBlock::None).into()
        };
        let mut message = terminal_message(target, StopReason::Error, Some(error.to_string()));
        record_stream_failure(
          (target.provider.as_str(), &target.id, target.api.as_str()),
          &mut message,
          &error,
        );
        Ok(message)
      })
    };
    fixture.faux_a.set_responses(vec![attempt(refused)]);
    fixture.faux_b.set_responses(vec![attempt(false)]);
    let message = drive_launch(&fixture, &key).await;
    assert_eq!(fixture.faux_a.state().call_count, 1);
    assert_eq!(fixture.faux_b.state().call_count, u64::from(refused));
    assert_eq!(
      *sends.lock().unwrap(),
      vec![(Some(key), Some(0)); 1 + usize::from(refused)]
    );
    assert_eq!(
      message.provider.as_str(),
      if refused { "faux-b" } else { "faux-a" }
    );
    assert!(eukhe_ai::utils::retry::is_stream_cut(&message));
  }
}

#[tokio::test]
async fn failover_attempts_keep_the_abort_signal_and_stream_clock() {
  let fixture = fixture(/*text_only*/ false);
  let model = fixture.faux_a.get_model();
  fixture
    .faux_a
    .set_responses(vec![error_step("503 Service Unavailable")]);
  let seen = Arc::new(Mutex::new(None));
  let record = Arc::clone(&seen);
  fixture.faux_b.set_responses(vec![FauxResponseStep::factory(
    move |_context, options, _state, _model| {
      let request = options.map(|options| &options.stream.request);
      *record.lock().unwrap_or_else(poisoned) = Some((
        request.is_some_and(|request| request.signal.is_some()),
        request.is_some_and(|request| request.stream_clock.is_some()),
      ));
      Ok(faux_assistant_message(
        "backup answer",
        FauxAssistantMessageOptions::default(),
      ))
    },
  )]);
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  assert_eq!(message.stop_reason, StopReason::Stop, "{message:?}");
  assert_eq!(
    *seen.lock().unwrap_or_else(poisoned),
    Some((true, true)),
    "the sibling attempt carries the signal and the stream clock"
  );
}

#[tokio::test]
async fn a_provider_outage_without_candidates_surfaces_the_failure() {
  let fixture = fixture_with(/*text_only*/ false, "solo-1");
  let model = fixture.faux_a.get_model();
  fixture
    .faux_a
    .set_responses(vec![error_step("503 Service Unavailable")]);
  let mut events = fixture.runtime.subscribe();
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  assert_eq!(message.stop_reason, StopReason::Error);
  assert_eq!(
    message.error_message.as_deref(),
    Some("503 Service Unavailable")
  );
  assert!(events.try_recv().is_err(), "no switch event: {message:?}");
  assert_eq!(fixture.runtime.quota_park(), None);
}

fn two_configured_models() -> serde_json::Value {
  serde_json::json!({
      "enabledModels": ["faux-a/shared-1", "faux-b/solo-1"],
      "retry": { "maxRetries": 0 },
  })
}

#[tokio::test]
async fn a_failed_model_hands_the_request_to_the_next_configured_model() {
  let outage = "503 Service Unavailable";
  check_handoff(error_step(outage), outage, 0).await;
  check_handoff(unsupported_message().into(), CODEX_UNSUPPORTED, 3).await;
}

async fn check_handoff(step: FauxResponseStep, error: &str, retries: u32) {
  let mut settings = two_configured_models();
  settings["retry"]["maxRetries"] = retries.into();
  let fixture = fixture_set(/*text_only*/ false, "solo-1", &settings);
  let model = fixture.faux_a.get_model();
  fixture.faux_a.set_responses(vec![step]);
  fixture
    .faux_b
    .set_responses(vec![FauxResponseStep::Message(Box::new(
      faux_assistant_message("second answer", FauxAssistantMessageOptions::default()),
    ))]);
  let mut events = fixture.runtime.subscribe();
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  assert_eq!(
    (
      message.provider.as_str(),
      message.stop_reason,
      answer_text(&message)
    ),
    ("faux-b", StopReason::Stop, "second answer".to_owned())
  );
  assert_eq!(switches(&mut events), vec![("faux-b/solo-1".to_owned(), 0)]);
  assert_eq!(
    fixture.runtime.model_moves(),
    vec![ModelMove {
      from: "faux-a/shared-1".to_owned(),
      to: "faux-b/solo-1".to_owned(),
      reason: format!("faux-a/shared-1 failed 1 time in a row ({error})"),
    }]
  );
}

#[tokio::test]
async fn an_expired_login_hands_the_request_to_a_signed_in_model() {
  let fixture = fixture_set(/*text_only*/ false, "solo-1", &two_configured_models());
  let model = fixture.faux_a.get_model();
  fixture.faux_a.set_responses(vec![error_step("never sent")]);
  fixture
    .faux_b
    .set_responses(vec![FauxResponseStep::Message(Box::new(
      faux_assistant_message("second answer", FauxAssistantMessageOptions::default()),
    ))]);
  fixture
    .runtime
    .inner
    .logins
    .lock()
    .unwrap_or_else(poisoned)
    .insert(
      ("faux-a".to_owned(), String::new()),
      "OAuth refresh failed for faux-a: invalid_grant".to_owned(),
    );
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  assert_eq!(
    (
      message.provider.as_str(),
      answer_text(&message),
      fixture.faux_a.get_pending_response_count(),
      fixture.runtime.model_moves(),
    ),
    (
      "faux-b",
      "second answer".to_owned(),
      1,
      vec![ModelMove {
        from: "faux-a/shared-1".to_owned(),
        to: "faux-b/solo-1".to_owned(),
        reason: "faux-a has no usable login (OAuth refresh failed for faux-a: invalid_grant)"
          .to_owned(),
      }]
    )
  );
}

fn codex_default() -> &'static str {
  eukhe_ai::quirks::provider_default_model("openai-codex").expect("openai-codex default")
}

fn expire_faux_a(fixture: &Fixture) {
  fixture
    .runtime
    .inner
    .logins
    .lock()
    .unwrap_or_else(poisoned)
    .insert(
      ("faux-a".to_owned(), String::new()),
      "OAuth refresh failed for faux-a: invalid_grant".to_owned(),
    );
}

#[tokio::test]
async fn an_expired_login_goes_on_with_a_signed_in_providers_default() {
  let codex = format!("openai-codex/{}", codex_default());
  let fixture = fixture_second(
    "openai-codex",
    codex_default(),
    &serde_json::json!({
        "allowedModels": ["faux-a/shared-1", codex],
        "retry": { "maxRetries": 0 },
    }),
  );
  let model = fixture.faux_a.get_model();
  fixture.faux_a.set_responses(vec![error_step("never sent")]);
  fixture
    .faux_b
    .set_responses(vec![FauxResponseStep::Message(Box::new(
      faux_assistant_message("default answer", FauxAssistantMessageOptions::default()),
    ))]);
  expire_faux_a(&fixture);
  let mut events = fixture.runtime.subscribe();
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  assert_eq!(
    (
      message.provider.as_str(),
      message.stop_reason,
      answer_text(&message),
      switches(&mut events),
      fixture.runtime.model_moves(),
      fixture.faux_a.get_pending_response_count(),
    ),
    (
      "openai-codex",
      StopReason::Stop,
      "default answer".to_owned(),
      vec![(codex.clone(), 0)],
      vec![ModelMove {
        from: "faux-a/shared-1".to_owned(),
        to: codex,
        reason: "faux-a has no usable login (OAuth refresh failed for faux-a: invalid_grant)"
          .to_owned(),
      }],
      1,
    )
  );
}

#[tokio::test]
async fn a_failed_credential_store_goes_on_with_a_signed_in_providers_default() {
  let codex = format!("openai-codex/{}", codex_default());
  let fixture = fixture_second(
    "openai-codex",
    codex_default(),
    &serde_json::json!({
        "allowedModels": ["faux-a/shared-1", codex],
        "retry": { "maxRetries": 0 },
    }),
  );
  let model = fixture.faux_a.get_model();
  let unreadable = Arc::new(AccountBook::new(fixture.dir.path()));
  let models = fixture
    .models
    .with_credentials(Arc::new(AuthJsonCredentialStore::new(unreadable)));
  let failure = drive(&models, &model, Vec::new()).await;
  assert_eq!(failure.stop_reason, StopReason::Error);
  let held = failure
    .error_message
    .clone()
    .expect("credential store error");
  fixture.faux_a.set_responses(vec![failure.into()]);
  fixture
    .faux_b
    .set_responses(vec![FauxResponseStep::Message(Box::new(
      faux_assistant_message("default answer", FauxAssistantMessageOptions::default()),
    ))]);
  let mut events = fixture.runtime.subscribe();
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  assert_eq!(
    (
      message.provider.as_str(),
      message.stop_reason,
      answer_text(&message),
      switches(&mut events),
      fixture.runtime.model_moves(),
    ),
    (
      "openai-codex",
      StopReason::Stop,
      "default answer".to_owned(),
      vec![(codex.clone(), 0)],
      vec![ModelMove {
        from: "faux-a/shared-1".to_owned(),
        to: codex,
        reason: format!("faux-a has no usable login ({held})"),
      }],
    )
  );
}

#[tokio::test]
async fn quoted_credential_errors_do_not_switch_models_or_expire_accounts() {
  let fixture = fixture_set(false, "solo-1", &two_configured_models());
  let model = fixture.faux_a.get_model();
  for report in [
    "No API key for provider: another-provider",
    "Quoted: Credential store modify failed for another-provider",
    "Quoted: The stored login expired and its refresh failed.",
  ] {
    fixture.faux_a.set_responses(vec![error_step(report)]);
    let response = drive(&fixture.models, &model, Vec::new()).await;
    assert_eq!(response.provider, model.provider);
    assert_eq!(response.error_message.as_deref(), Some(report));
    assert_eq!(fixture.runtime.model_moves(), []);
    assert_eq!(fixture.runtime.account_switches(), []);
  }
}

#[tokio::test]
async fn an_expired_login_goes_on_with_a_default_never_the_memory_model() {
  let codex = format!("openai-codex/{}", codex_default());
  let fixture = fixture_second(
    "openai-codex",
    codex_default(),
    &serde_json::json!({
        "allowedModels": ["faux-a/shared-1", codex, "faux-memory/summarizer"],
        "memory": { "model": "faux-memory/summarizer" },
        "retry": { "maxRetries": 0 },
    }),
  );
  let memory = faux_provider(RegisterFauxProviderOptions {
    provider: Some("faux-memory".to_owned()),
    models: Some(vec![FauxModelDefinition::new("summarizer")]),
    ..RegisterFauxProviderOptions::default()
  });
  fixture.models.set_provider(memory.provider.clone());
  memory.set_responses(vec![FauxResponseStep::Message(Box::new(
    faux_assistant_message("memory answer", FauxAssistantMessageOptions::default()),
  ))]);
  let model = fixture.faux_a.get_model();
  fixture.faux_a.set_responses(vec![error_step("never sent")]);
  fixture
    .faux_b
    .set_responses(vec![FauxResponseStep::Message(Box::new(
      faux_assistant_message("default answer", FauxAssistantMessageOptions::default()),
    ))]);
  expire_faux_a(&fixture);
  let mut events = fixture.runtime.subscribe();
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  assert_eq!(
    (
      message.provider.as_str(),
      answer_text(&message),
      switches(&mut events),
      memory.get_pending_response_count(),
    ),
    (
      "openai-codex",
      "default answer".to_owned(),
      vec![(codex, 0)],
      1,
    )
  );
}

#[tokio::test]
async fn a_dead_login_is_not_tried_again_in_the_run() {
  let fixture = fixture_set(/*text_only*/ false, "solo-1", &two_configured_models());
  let model = fixture.faux_a.get_model();
  fixture
    .faux_a
    .set_responses(vec![error_step("sent on the dead login")]);
  let answer = |text: &str| {
    FauxResponseStep::Message(Box::new(faux_assistant_message(
      text,
      FauxAssistantMessageOptions::default(),
    )))
  };
  fixture
    .faux_b
    .set_responses(vec![answer("first answer"), answer("second answer")]);
  expire_faux_a(&fixture);
  let hello = || vec![user_message(UserContent::Text("hello".to_owned()))];
  let first = drive(&fixture.models, &model, hello()).await;
  let mut events = fixture.runtime.subscribe();
  let second = drive(&fixture.models, &model, hello()).await;
  assert_eq!(
    (
      answer_text(&first),
      second.provider.as_str(),
      answer_text(&second),
      switches(&mut events),
      fixture.faux_a.get_pending_response_count(),
      fixture.runtime.model_moves().len(),
    ),
    (
      "first answer".to_owned(),
      "faux-b",
      "second answer".to_owned(),
      Vec::new(),
      1,
      1,
    )
  );
}

struct CountingOAuth {
  refreshes: std::sync::atomic::AtomicUsize,
  credential: OAuthCredential,
}

impl OAuthAuth for CountingOAuth {
  // The trait returns a borrowed name; this one is a literal.
  #[allow(clippy::unnecessary_literal_bound)]
  fn name(&self) -> &str {
    "Counting"
  }

  fn login(
    &self,
    _interaction: ProviderAuthInteraction,
    _options: Option<LoginOptions>,
  ) -> BoxFuture<'_, Result<OAuthCredential, Thrown>> {
    let credential = self.credential.clone();
    Box::pin(async move { Ok(credential) })
  }

  fn refresh(
    &self,
    mut credential: OAuthCredential,
    _signal: AbortSignal,
  ) -> BoxFuture<'_, Result<OAuthCredential, Thrown>> {
    self
      .refreshes
      .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    credential.expires = self.credential.expires;
    Box::pin(async move { Ok(credential) })
  }
}

struct Unasked;

impl eukhe_ai::auth::AuthInteraction for Unasked {
  fn signal(&self) -> Option<AbortSignal> {
    None
  }

  fn prompt(&self, _prompt: eukhe_ai::auth::AuthPrompt) -> BoxFuture<'_, Result<String, Thrown>> {
    Box::pin(async { Ok(String::new()) })
  }

  fn notify(&self, _event: eukhe_ai::auth::AuthEvent) {}
}

#[tokio::test]
async fn a_dead_login_is_never_refreshed_until_a_new_login() {
  let fixture = fixture(/*text_only*/ false);
  let inner = &fixture.runtime.inner;
  let fresh = OAuthCredential::new("rt-new", "at-new", 4_102_444_800_000.0);
  let oauth = Arc::new(CountingOAuth {
    refreshes: std::sync::atomic::AtomicUsize::new(0),
    credential: fresh.clone(),
  });
  let watch = login_watch(inner, &oauth);
  let error = "OAuth refresh failed for faux-a: invalid_grant";
  inner.dead_logins.lock().unwrap_or_else(poisoned).insert(
    ("faux-a".to_owned(), String::new()),
    DeadLogin {
      error: error.to_owned(),
      moved_to: fixture.faux_b.get_model(),
    },
  );
  let stale = OAuthCredential::new("rt-old", "at-old", 0.0);
  let signal = || eukhe_chord::context::AbortController::new().signal();
  let refreshes = || oauth.refreshes.load(std::sync::atomic::Ordering::SeqCst);
  let kept = watch.refresh(stale.clone(), signal()).await.unwrap();
  let dead_refresh = (
    kept == stale,
    take_login_failure(
      &inner.logins,
      &ProviderId::parse("faux-a"),
      &RequestAccount::Untracked,
    ),
    refreshes(),
  );
  let login = ProviderAuthInteraction::new(Arc::new(Unasked), signal());
  let logged_in = watch.login(login, None).await.unwrap();
  let after_login = watch.refresh(logged_in.clone(), signal()).await.unwrap();
  assert_eq!(
    (
      dead_refresh,
      logged_in == fresh,
      after_login == fresh,
      inner
        .dead_logins
        .lock()
        .unwrap_or_else(poisoned)
        .contains_key(&("faux-a".to_owned(), String::new())),
      refreshes(),
    ),
    ((true, Some(error.to_owned()), 0), true, true, false, 1)
  );
}

fn login_watch(inner: &Inner, oauth: &Arc<CountingOAuth>) -> LoginWatch {
  LoginWatch {
    oauth: Arc::clone(oauth) as Arc<dyn OAuthAuth>,
    provider: "faux-a".to_owned(),
    logins: Arc::clone(&inner.logins),
    dead: Arc::clone(&inner.dead_logins),
    accounts: Arc::clone(&inner.accounts),
    runtime: std::sync::Weak::new(),
  }
}

fn oauth_login(email: &str) -> OAuthCredential {
  OAuthCredential::new(
    format!("rt-{email}"),
    format!("at-{email}"),
    4_102_444_800_000.0,
  )
  .with_extra(
    eukhe_ai::auth::oauth::EMAIL_EXTRA,
    serde_json::Value::String(email.to_owned()),
  )
}

#[tokio::test]
async fn a_new_login_clears_the_dead_login_of_its_account() {
  let fixture = fixture(/*text_only*/ false);
  let inner = &fixture.runtime.inner;
  let (first, second) = (oauth_login("a@x.com"), oauth_login("b@x.com"));
  std::fs::write(
    fixture
      .dir
      .path()
      .join("agent")
      .join(crate::providers::auth::AUTH_FILE_NAME),
    serde_json::json!({ "faux-a": { "accounts": [first, second] } }).to_string(),
  )
  .expect("auth.json");
  let identity =
    |credential: &OAuthCredential| eukhe_ai::auth::oauth::oauth_identity("faux-a", credential);
  let oauth = Arc::new(CountingOAuth {
    refreshes: std::sync::atomic::AtomicUsize::new(0),
    credential: first.clone(),
  });
  let watch = login_watch(inner, &oauth);
  let error = "OAuth refresh failed for faux-a: invalid_grant";
  for credential in [&first, &second] {
    inner.dead_logins.lock().unwrap_or_else(poisoned).insert(
      ("faux-a".to_owned(), identity(credential)),
      DeadLogin {
        error: error.to_owned(),
        moved_to: fixture.faux_b.get_model(),
      },
    );
  }
  let _step = inner.accounts.step(
    "faux-a",
    &mut AccountRoute::default(),
    AccountFailure::Login,
    now_millis(),
    0,
    0,
  );
  let signal = || eukhe_chord::context::AbortController::new().signal();
  let refreshes = || oauth.refreshes.load(std::sync::atomic::Ordering::SeqCst);
  let dead = |credential: &OAuthCredential| {
    (
      inner
        .dead_logins
        .lock()
        .unwrap_or_else(poisoned)
        .contains_key(&("faux-a".to_owned(), identity(credential))),
      inner.accounts.is_dead("faux-a", &identity(credential)),
    )
  };
  let before = (dead(&first), dead(&second));
  let _kept = watch.refresh(first.clone(), signal()).await.unwrap();
  let dead_refresh = (
    take_login_failure(
      &inner.logins,
      &ProviderId::parse("faux-a"),
      &RequestAccount::Stored(Arc::from(identity(&first))),
    ),
    refreshes(),
  );
  let login = ProviderAuthInteraction::new(Arc::new(Unasked), signal());
  let _logged_in = watch.login(login, None).await.unwrap();
  let after = (dead(&first), dead(&second));
  let _refreshed = watch.refresh(first.clone(), signal()).await.unwrap();
  assert_eq!(
    (before, dead_refresh, after, refreshes()),
    (
      ((true, true), (true, false)),
      (Some(error.to_owned()), 0),
      ((false, false), (true, false)),
      1
    )
  );
}

#[tokio::test]
async fn a_dead_login_of_one_account_goes_on_with_the_next_account() {
  let fixture = fixture_set(/*text_only*/ false, "solo-1", &two_configured_models());
  two_faux_a_accounts(&fixture);
  let model = fixture.faux_a.get_model();
  let answer = |text: &str| {
    FauxResponseStep::Message(Box::new(faux_assistant_message(
      text,
      FauxAssistantMessageOptions::default(),
    )))
  };
  fixture
    .faux_a
    .set_responses(vec![answer("second account"), answer("still second")]);
  fixture.faux_b.set_responses(vec![answer("other model")]);
  fixture
    .runtime
    .inner
    .dead_logins
    .lock()
    .unwrap_or_else(poisoned)
    .insert(
      ("faux-a".to_owned(), "key ...111111".to_owned()),
      DeadLogin {
        error: "OAuth refresh failed for faux-a: invalid_grant".to_owned(),
        moved_to: fixture.faux_b.get_model(),
      },
    );
  expire_faux_a(&fixture);
  let hello = || vec![user_message(UserContent::Text("hello".to_owned()))];
  let first = drive(&fixture.models, &model, hello()).await;
  let second = drive(&fixture.models, &model, hello()).await;
  let account_switches: Vec<(String, String, bool)> = account_switches_cut(&fixture)
    .into_iter()
    .map(|(provider, to, cause)| {
      let login = cause.starts_with("key ...111111 has no usable login");
      (provider, to, login)
    })
    .collect();
  assert_eq!(
    (
      (first.provider.as_str(), answer_text(&first)),
      (second.provider.as_str(), answer_text(&second)),
      account_switches,
      fixture.runtime.model_moves(),
      fixture.runtime.pinned_accounts().get("faux-a").cloned(),
      fixture.faux_b.get_pending_response_count(),
    ),
    (
      ("faux-a", "second account".to_owned()),
      ("faux-a", "still second".to_owned()),
      vec![("faux-a".to_owned(), "key ...222222".to_owned(), true)],
      Vec::new(),
      Some("key ...222222".to_owned()),
      1,
    )
  );
}

#[tokio::test]
async fn an_expired_login_with_no_model_left_ends_with_the_login_report() {
  let fixture = fixture_second(
    "openai-codex",
    codex_default(),
    &serde_json::json!({
        "allowedModels": ["faux-a/shared-1"],
        "retry": { "maxRetries": 0 },
    }),
  );
  let model = fixture.faux_a.get_model();
  fixture.faux_a.set_responses(vec![error_step("never sent")]);
  fixture
    .faux_b
    .set_responses(vec![FauxResponseStep::Message(Box::new(
      faux_assistant_message("default answer", FauxAssistantMessageOptions::default()),
    ))]);
  expire_faux_a(&fixture);
  let mut events = fixture.runtime.subscribe();
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  assert_eq!(
    (
      message.provider.as_str(),
      message.stop_reason,
      message.error_message.as_deref(),
      switches(&mut events),
      fixture.runtime.model_moves(),
      fixture.faux_a.get_pending_response_count(),
      fixture.faux_b.get_pending_response_count(),
    ),
    (
      "faux-a",
      StopReason::Error,
      Some(
        "The run ended: faux-a has no usable login (OAuth refresh failed for faux-a: invalid_grant), and no other signed-in provider can take the run. Fix: run eukhe and type /login faux-a"
      ),
      Vec::new(),
      Vec::new(),
      1,
      1,
    )
  );
}

#[tokio::test]
async fn a_selected_model_never_dispatches_to_an_unconfigured_signed_in_default() {
  let fixture = fixture_second(
    "openai-codex",
    codex_default(),
    &serde_json::json!({
      "modelRoles": { "all": "faux-a/shared-1" },
      "retry": { "maxRetries": 0 },
    }),
  );
  expire_faux_a(&fixture);
  fixture
    .faux_b
    .set_responses(vec![error_step("must not dispatch")]);
  let message = drive(
    &fixture.models,
    &fixture.faux_a.get_model(),
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  assert_eq!(
    (
      message.provider.as_str(),
      message.stop_reason,
      fixture.faux_b.get_pending_response_count()
    ),
    ("faux-a", StopReason::Error, 1)
  );
}

#[tokio::test]
async fn an_expired_login_whose_default_fails_ends_with_the_login_report() {
  let codex = format!("openai-codex/{}", codex_default());
  let fixture = fixture_second(
    "openai-codex",
    codex_default(),
    &serde_json::json!({
        "allowedModels": ["faux-a/shared-1", codex],
        "retry": { "maxRetries": 0 },
    }),
  );
  let model = fixture.faux_a.get_model();
  fixture.faux_a.set_responses(vec![error_step("never sent")]);
  fixture
    .faux_b
    .set_responses(vec![error_step("No API key for provider: openai-codex")]);
  expire_faux_a(&fixture);
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  assert_eq!(
    (message.stop_reason, message.error_message),
    (
      StopReason::Error,
      Some(format!(
        "The run ended: faux-a has no usable login (OAuth refresh failed for faux-a: invalid_grant), and no other signed-in provider can take the run. Fix: run eukhe and type /login faux-a (failover to {codex} failed too: No API key for provider: openai-codex)"
      )),
    )
  );
}

#[tokio::test]
async fn an_image_request_skips_a_text_only_same_id_sibling() {
  let fixture = fixture_with(/*text_only*/ true, "shared-1");
  fixture
    .faux_b
    .set_responses(vec![error_step("503 primary")]);
  fixture
    .faux_a
    .set_responses(vec![error_step("wrong route")]);
  let message = drive(
    &fixture.models,
    &fixture.faux_b.get_model(),
    vec![user_message(UserContent::Blocks(vec![
      eukhe_types::pi_ai::UserContentBlock::Image(ImageContent {
        data: "aGk=".to_owned(),
        mime_type: "image/png".to_owned(),
      }),
    ]))],
  )
  .await;
  assert_eq!(message.error_message.as_deref(), Some("503 primary"));
  assert_eq!(fixture.faux_a.get_pending_response_count(), 1);
}

struct Unconfigured;

impl eukhe_ai::auth::ApiKeyAuth for Unconfigured {
  // The trait returns a borrowed name; this one is a literal.
  #[allow(clippy::unnecessary_literal_bound)]
  fn name(&self) -> &str {
    "Unconfigured"
  }

  fn resolve(
    &self,
    _input: eukhe_ai::auth::ApiKeyResolveInput,
  ) -> futures::future::BoxFuture<
    '_,
    Result<Option<eukhe_ai::auth::AuthResult>, eukhe_ai::utils::diagnostics::Thrown>,
  > {
    Box::pin(async { Ok(None) })
  }
}

#[tokio::test]
async fn a_selected_model_uses_only_configured_same_id_siblings() {
  for (enabled, expected) in [(Vec::new(), 1), (vec!["faux-b/shared-1"], 0)] {
    let fixture = fixture_set(
      false,
      "shared-1",
      &serde_json::json!({ "enabledModels": enabled }),
    );
    fixture.runtime.reset_model_failover();
    fixture
      .faux_a
      .set_responses(vec![error_step("503 Service Unavailable")]);
    fixture
      .faux_b
      .set_responses(vec![FauxResponseStep::Message(Box::new(
        faux_assistant_message("backup answer", FauxAssistantMessageOptions::default()),
      ))]);
    let message = drive(
      &fixture.models,
      &fixture.faux_a.get_model(),
      vec![user_message(UserContent::Text("hello".to_owned()))],
    )
    .await;
    assert_eq!(fixture.faux_b.get_pending_response_count(), expected);
    assert_eq!(message.stop_reason == StopReason::Stop, expected == 0);
  }
}

#[tokio::test]
async fn a_sibling_without_credentials_never_receives_the_request() {
  let fixture = fixture(/*text_only*/ false);
  let mut sibling = (*fixture.models.get_provider("faux-b").expect("faux-b")).clone();
  sibling.auth = eukhe_ai::auth::ProviderAuth {
    api_key: Some(Arc::new(Unconfigured)),
    oauth: None,
  };
  fixture.models.set_provider(sibling);
  let model = fixture.faux_a.get_model();
  fixture
    .faux_a
    .set_responses(vec![error_step("503 Service Unavailable")]);
  fixture
    .faux_b
    .set_responses(vec![FauxResponseStep::Message(Box::new(
      faux_assistant_message("backup answer", FauxAssistantMessageOptions::default()),
    ))]);
  let mut events = fixture.runtime.subscribe();
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  assert_eq!(
    (
      message.provider.as_str(),
      message.stop_reason,
      message.error_message.as_deref()
    ),
    ("faux-a", StopReason::Error, Some("503 Service Unavailable"))
  );
  assert_eq!(switches(&mut events), Vec::<(String, u64)>::new());
  assert_eq!(fixture.faux_b.get_pending_response_count(), 1);
}

#[tokio::test]
async fn configured_backup_must_be_available_to_the_serving_account() {
  let fixture = fixture_set(
    false,
    "restricted",
    &serde_json::json!({ "model": { "backups": ["faux-b/restricted"] } }),
  );
  let mut provider = (*fixture.models.get_provider("faux-b").unwrap()).clone();
  let restricted = fixture.faux_b.get_model();
  let mut allowed = restricted.clone();
  allowed.id = "included".into();
  let listed: Arc<[eukhe_types::pi_ai::AnyModel]> = Arc::new([
    eukhe_types::pi_ai::AnyModel::Chat(restricted),
    eukhe_types::pi_ai::AnyModel::Chat(allowed),
  ]);
  provider.get_models = Arc::new(move || Ok(Arc::clone(&listed)));
  provider.filter_models = Some(Arc::new(|mut models, _| {
    models.retain(|model| model.id.as_ref() == "included");
    models
  }));
  fixture.models.set_provider(provider);
  fixture
    .faux_a
    .set_responses(vec![error_step("model not supported")]);
  fixture.faux_b.set_responses(vec![error_step("wrong send")]);
  let message = drive(&fixture.models, &fixture.faux_a.get_model(), Vec::new()).await;
  assert_eq!(
    message.error_message.as_deref(),
    Some("model not supported")
  );
  assert_eq!(fixture.faux_b.get_pending_response_count(), 1);
}

#[tokio::test]
async fn redispatch_without_credentials_stops_before_transport() {
  let fixture = fixture_with(false, "shared-1");
  let model = fixture.faux_a.get_model();
  let mut provider = (*fixture.models.get_provider("faux-a").expect("faux-a")).clone();
  provider.auth = eukhe_ai::auth::ProviderAuth {
    api_key: Some(Arc::new(Unconfigured)),
    oauth: None,
  };
  fixture.models.set_provider(provider);
  fixture.faux_a.set_responses(vec![error_step("wrong send")]);
  let dispatch = original_dispatch(
    &fixture.runtime.inner,
    &model,
    CarriedOptions::default(),
    true,
  );
  let context = TranscriptContext::from_normalized_messages(Vec::new());
  let message = dispatch(&model, &context).result().await;
  assert_eq!(
    message.error_message.as_deref(),
    Some("No API key for provider: faux-a")
  );
  assert_eq!(
    backups::trigger(&message, None),
    Some(backups::Trigger::AuthRejected)
  );
  assert_eq!(fixture.faux_a.get_pending_response_count(), 1);
}

#[tokio::test]
async fn redispatch_drops_the_previous_accounts_endpoint() {
  let fixture = fixture_with(false, "shared-1");
  let mut model = fixture.faux_a.get_model();
  let catalog_url = model.base_url.clone();
  model.base_url = "https://previous-account.invalid".into();
  let inner = &fixture.runtime.inner;
  let endpoint = Arc::new(Mutex::new(None));
  {
    let mut originals = inner.originals.lock().unwrap();
    let streams = originals.get_mut("faux-a").expect("registered provider");
    let send = Arc::clone(&streams.1);
    let endpoint = Arc::clone(&endpoint);
    streams.1 = Arc::new(move |model, context, options| {
      *endpoint.lock().unwrap() = Some(model.base_url.clone());
      send(model, context, options)
    });
  }
  fixture
    .faux_a
    .set_responses(vec![error_step("contacted catalog endpoint")]);
  let dispatch = original_dispatch(inner, &model, CarriedOptions::default(), true);
  let context = TranscriptContext::from_normalized_messages(Vec::new());
  let message = dispatch(&model, &context).result().await;
  assert_eq!(
    message.error_message.as_deref(),
    Some("contacted catalog endpoint")
  );
  assert_eq!(*endpoint.lock().unwrap(), Some(catalog_url));
}

#[tokio::test]
async fn a_failed_failover_surfaces_the_primary_error_and_names_the_backup() {
  let fixture = fixture(/*text_only*/ false);
  let model = fixture.faux_a.get_model();
  fixture
    .faux_a
    .set_responses(vec![error_step("503 Service Unavailable")]);
  fixture
    .faux_b
    .set_responses(vec![error_step("401 invalid x-api-key")]);
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  assert_eq!(
    (
      message.stop_reason,
      message.provider.as_str(),
      message.error_message.as_deref()
    ),
    (
      StopReason::Error,
      "faux-a",
      Some(
        "503 Service Unavailable (failover to faux-b/shared-1 failed too: 401 invalid x-api-key)"
      )
    )
  );
}

#[tokio::test]
async fn a_failed_failover_parks_on_the_primary_quota() {
  let fixture = fixture(/*text_only*/ false);
  let model = fixture.faux_a.get_model();
  fixture.faux_a.set_responses(vec![quota_step(3_600_000)]);
  fixture
    .faux_b
    .set_responses(vec![error_step("401 invalid x-api-key")]);
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  let text = message.error_message.as_deref().unwrap_or_default();
  assert!(
    fixture.runtime.quota_park().is_some()
      && text.contains("429 rate limit")
      && text.ends_with("(failover to faux-b/shared-1 failed too: 401 invalid x-api-key)"),
    "{text}"
  );
}

#[tokio::test]
async fn a_backup_quota_block_never_parks() {
  let settings = serde_json::json!({
      "retry": { "failover": { "baseDelayMs": 1, "maxDelayMs": 4 } }
  });
  let fixture = fixture_set(/*text_only*/ false, "shared-1", &settings);
  let model = fixture.faux_a.get_model();
  fixture.faux_a.set_responses(vec![
    error_step("503 Service Unavailable"),
    error_step("503 still down"),
  ]);
  fixture.faux_b.set_responses(vec![quota_step(3_600_000)]);
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  assert_eq!(
    (
      fixture.runtime.quota_park().is_none(),
      message.error_message.as_deref()
    ),
    (
      true,
      Some("503 still down (failover to faux-b/shared-1 failed too: 429 rate limit)")
    )
  );
}

#[tokio::test]
async fn a_pending_backup_after_a_switch_parks_on_the_primary_quota() {
  let fixture = fixture(/*text_only*/ false);
  let model = fixture.faux_a.get_model();
  fixture.faux_a.set_responses(vec![quota_step(3_600_000)]);
  let mut pending = faux_assistant_message("", FauxAssistantMessageOptions::default());
  pending.stop_reason = StopReason::Pending;
  fixture
    .faux_b
    .set_responses(vec![FauxResponseStep::Message(Box::new(pending))]);
  let mut events = fixture.runtime.subscribe();
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  let mut recovered = false;
  while let Ok(event) = events.try_recv() {
    if let ProviderWireEvent::AutoRetryEnd { success: true, .. } = event {
      recovered = true;
    }
  }
  let text = message.error_message.as_deref().unwrap_or_default();
  assert!(
    fixture.runtime.quota_park().is_some()
      && !recovered
      && text.contains("429 rate limit")
      && text.contains(" (failover to faux-b/shared-1 failed too: ")
      && text.ends_with(')'),
    "parked {:?}, recovered {recovered}: {text}",
    fixture.runtime.quota_park().is_some()
  );
}

#[tokio::test]
async fn a_raw_pending_sibling_keeps_the_primary_quota_and_names_the_failed_sibling() {
  let fixture = fixture(/*text_only*/ false);
  fixture.faux_a.set_responses(vec![quota_step(3_600_000)]);
  fixture
    .runtime
    .inner
    .originals
    .lock()
    .unwrap_or_else(poisoned)
    .get_mut("faux-b")
    .expect("sibling streams")
    .1 = Arc::new(|_, _, _| raw_pending_stream());
  let message = drive(&fixture.models, &fixture.faux_a.get_model(), Vec::new()).await;
  assert_eq!(
    (
      message.stop_reason,
      message.provider.as_str(),
      fixture.runtime.quota_park().is_some()
    ),
    (StopReason::Error, "faux-a", true)
  );
  let error = message
    .error_message
    .expect("park reason and sibling error");
  assert!(
    error.ends_with("429 rate limit (failover to faux-b/shared-1 failed too: Unknown error)"),
    "{error}"
  );
}

fn switches(events: &mut broadcast::Receiver<ProviderWireEvent>) -> Vec<(String, u64)> {
  let mut seen = Vec::new();
  while let Ok(event) = events.try_recv() {
    match event {
      ProviderWireEvent::AutoRetryStart {
        backup_model,
        delay_ms,
        ..
      } => seen.push((backup_model, delay_ms)),
      ProviderWireEvent::AutoRetryEnd { .. } | ProviderWireEvent::PromptProgress(_) => {}
    }
  }
  seen
}

#[tokio::test]
async fn cancelling_a_return_wait_reports_the_siblings_current_failure() {
  let fixture = fixture_set(
    /*text_only*/ false,
    "shared-1",
    &serde_json::json!({
        "retry": { "failover": { "baseDelayMs": 30000, "maxDelayMs": 30000 } }
    }),
  );
  fixture
    .faux_a
    .set_responses(vec![error_step("503 primary")]);
  fixture
    .faux_b
    .set_responses(vec![error_step("503 sibling")]);
  let model = fixture.faux_a.get_model();
  let inner = &fixture.runtime.inner;
  let cancel = eukhe_chord::context::AbortController::new();
  let carried = CarriedOptions {
    signal: Some(cancel.signal()),
    ..CarriedOptions::default()
  };
  let mut events = fixture.runtime.subscribe();
  let dispatch = original_dispatch(inner, &model, carried.clone(), /*simple*/ true);
  let stream = dispatch_request(
    Arc::clone(inner),
    model,
    TranscriptContext::from_normalized_messages(Vec::new()),
    dispatch,
    carried,
    /*simple*/ true,
  );
  let (first, second, message) = tokio::time::timeout(Duration::from_secs(5), async {
    let first = events.recv().await.expect("switch to sibling");
    let second = events.recv().await.expect("wait to return");
    cancel.abort(None);
    let message = stream.result().await;
    (first, second, message)
  })
  .await
  .expect("cancellation must interrupt the wait");
  assert!(matches!(
    first,
    ProviderWireEvent::AutoRetryStart {
      attempt: 1,
      delay_ms: 0,
      ..
    }
  ));
  assert!(matches!(
    second,
    ProviderWireEvent::AutoRetryStart {
      attempt: 2,
      delay_ms: 30000,
      ..
    }
  ));
  assert_eq!(
    (
      message.stop_reason,
      message.provider.as_str(),
      message.error_message.as_deref()
    ),
    (StopReason::Aborted, "faux-b", Some("503 sibling"))
  );
}

#[tokio::test]
async fn failover_returns_to_a_provider_only_after_its_backoff() {
  let settings = serde_json::json!({
      "retry": { "failover": { "maxRetries": 6, "baseDelayMs": 1, "maxDelayMs": 4 } }
  });
  let fixture = fixture_set(/*text_only*/ false, "shared-1", &settings);
  let model = fixture.faux_a.get_model();
  let outage = || {
    (0..8)
      .map(|_| error_step("503 Service Unavailable"))
      .collect()
  };
  fixture.faux_a.set_responses(outage());
  fixture.faux_b.set_responses(outage());
  let mut events = fixture.runtime.subscribe();
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  assert_eq!(message.stop_reason, StopReason::Error);
  let (a, b) = ("faux-a/shared-1".to_owned(), "faux-b/shared-1".to_owned());
  assert_eq!(
    switches(&mut events),
    [
      (b.clone(), 0),
      (a.clone(), 1),
      (b.clone(), 2),
      (a.clone(), 4),
      (b, 4),
      (a, 4),
    ]
  );
}

#[tokio::test(start_paused = true)]
async fn retry_after_survives_failover_and_governs_the_next_wait() {
  use crate::session::admission::{AdmissionFeedback, AdmissionOutcome};
  use eukhe_ai::utils::retry::{retry_wait, server_retry_after_ms, RetryDelay, RetryWait};
  use eukhe_ai::utils::stream_failure::{record_stream_failure, ProviderError};

  let settings = serde_json::json!({
      "retry": { "failover": { "maxRetries": 2, "baseDelayMs": 1, "maxDelayMs": 4000 } }
  });
  let fixture = fixture_set(false, "shared-1", &settings);
  let model = fixture.faux_a.get_model();
  let failure = ProviderError::from_http_status_body(
    429,
    r#"{"error":{"message":"Rate limit reached","type":"rate_limit_error"}}"#,
    HashMap::from([("Retry-After".to_owned(), "7".to_owned())]),
  );
  let mut limited = terminal_message(&model, StopReason::Error, Some(failure.to_string()));
  record_stream_failure(
    (model.provider.as_str(), &model.id, model.api.as_str()),
    &mut limited,
    &failure,
  );
  fixture
    .faux_a
    .set_responses(vec![quota_step(1_500), limited.into()]);
  fixture.faux_b.set_responses(vec![quota_step(2_000)]);
  let mut events = fixture.runtime.subscribe();
  let message = drive(&fixture.models, &model, Vec::new()).await;
  assert_eq!(
    switches(&mut events),
    [
      ("faux-b/shared-1".to_owned(), 0),
      ("faux-a/shared-1".to_owned(), 1_500),
    ]
  );
  assert_eq!(message.provider, model.provider);
  assert_eq!(server_retry_after_ms(&message), Some(7_000.0));
  assert_eq!(
    AdmissionFeedback::of(&message),
    AdmissionFeedback {
      outcome: AdmissionOutcome::RateLimited,
      retry_after_ms: Some(7_000),
    }
  );
  let wait = |cap| {
    retry_wait(
      RetryDelay {
        base_delay_ms: 100.0,
        max_agent_delay_ms: Some(cap),
      },
      1,
      &message,
    )
  };
  assert_eq!(wait(7_000.0), RetryWait::After(7_000.0));
  assert_eq!(
    wait(4_000.0),
    RetryWait::Refused {
      server_ms: 7_000.0,
      cap_ms: 4_000.0,
    }
  );
}

#[tokio::test]
async fn failover_never_returns_at_once() {
  let settings = serde_json::json!({ "retry": { "failover": { "baseDelayMs": 0 } } });
  let fixture = fixture_set(/*text_only*/ false, "shared-1", &settings);
  let model = fixture.faux_a.get_model();
  let outage = || {
    (0..8)
      .map(|_| error_step("503 Service Unavailable"))
      .collect()
  };
  fixture.faux_a.set_responses(outage());
  fixture.faux_b.set_responses(outage());
  let mut events = fixture.runtime.subscribe();
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  assert_eq!(
    (
      message.stop_reason,
      switches(&mut events),
      fixture.faux_a.get_pending_response_count(),
      fixture.faux_b.get_pending_response_count(),
    ),
    (
      StopReason::Error,
      vec![("faux-b/shared-1".to_owned(), 0)],
      7,
      7
    )
  );
}

fn quota_step(reset_ms: u64) -> FauxResponseStep {
  FauxResponseStep::factory(move |_, _, _, _| {
    let mut details = JsonObject::new();
    details.insert("kind".to_owned(), serde_json::json!("rate_limit"));
    details.insert("retryAfterMs".to_owned(), serde_json::json!(reset_ms));
    let mut message: AssistantMessage =
      faux_assistant_message("", FauxAssistantMessageOptions::default());
    message.stop_reason = StopReason::Error;
    message.error_message = Some("429 rate limit".to_owned());
    message.diagnostics = Some(vec![eukhe_types::pi_ai::AssistantMessageDiagnostic {
      kind: eukhe_types::pi_ai::DiagnosticKind::ProviderStreamFailure,
      error: None,
      details: Some(details),
    }]);
    message.usage = Usage::default();
    Ok(message)
  })
}

#[tokio::test]
async fn a_quota_failure_with_a_far_reset_parks_until_the_reset() {
  let fixture = fixture_with(/*text_only*/ false, "other-1");
  let model = fixture.faux_a.get_model();
  fixture.faux_a.set_responses(vec![quota_step(3_600_000)]);
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  let parked = message.error_message.as_deref().unwrap_or_default();
  assert!(
            parked.contains("Session parked until")
                && parked.contains("and stays parked: no scheduler runs here to wake it, and the session is not saved (retry.provider.waitForUsage.pauseUntilReset): 429 rate limit"),
            "{parked}"
        );
  assert!(fixture.runtime.quota_park().is_some());
  let store = AgentCronJobStore::new(fixture.dir.path().join("agent").join("cron-jobs.json"));
  let wakes = store
    .list()
    .into_iter()
    .filter(|job| job.label.as_deref() == Some(QUOTA_RESUME_CRON_LABEL))
    .collect::<Vec<_>>();
  assert_eq!(wakes.len(), 1, "{:?}", store.list());
  assert_eq!(wakes[0].status, JobStatus::Active);
  assert_eq!(wakes[0].prompt, QUOTA_RESUME_MARKER_TEXT);
  let kinds: Vec<&str> = message
    .diagnostics
    .iter()
    .flatten()
    .map(|diagnostic| diagnostic.kind.as_str())
    .collect();
  assert_eq!(
    (
      kinds,
      eukhe_ai::utils::retry::server_retry_after_ms(&message),
      is_retryable_assistant_error(&message),
    ),
    (
      vec!["provider_stream_failure", QUOTA_PARK_DIAGNOSTIC],
      Some(3_600_000.0),
      false
    )
  );
}

#[tokio::test]
async fn a_park_a_scheduler_wakes_will_resume_automatically() {
  let dir = tempfile::tempdir().expect("tempdir");
  let hook: crate::orchestration::cron::rlm_heartbeat::RlmHeartbeatMutationHook =
    Arc::new(|_| Box::pin(async {}));
  let cron = crate::orchestration::cron::rlm_heartbeat::KernelCronWiring {
    store: Arc::new(AgentCronJobStore::new(dir.path().join("cron-jobs.json"))),
    binding: None,
    mutation_hook: Some(hook),
  };
  let fixture = fixture_wired(
    false,
    faux_model("faux-b", FauxModelDefinition::new("other-1")),
    &serde_json::json!({}),
    Some(cron),
  );
  let model = fixture.faux_a.get_model();
  fixture.faux_a.set_responses(vec![quota_step(3_600_000)]);
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  let parked = message.error_message.as_deref().unwrap_or_default();
  assert!(
        parked.contains(
            "(the reset plus 30 s) and will resume automatically (retry.provider.waitForUsage.pauseUntilReset): 429 rate limit"
        ),
        "{parked}"
    );
}

#[tokio::test]
async fn a_quota_reset_inside_the_bounded_wait_keeps_the_failure() {
  let fixture = fixture_with(/*text_only*/ false, "other-1");
  let model = fixture.faux_a.get_model();
  fixture.faux_a.set_responses(vec![quota_step(1_000)]);
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  assert_eq!(message.error_message.as_deref(), Some("429 rate limit"));
  assert_eq!(fixture.runtime.quota_park(), None);
}

#[tokio::test]
async fn images_on_a_text_only_model_fail_with_the_image_model_refusal() {
  let fixture = fixture(/*text_only*/ true);
  let model = fixture.faux_a.get_model();
  fixture
    .faux_a
    .set_responses(vec![FauxResponseStep::Message(Box::new(
      faux_assistant_message("never reached", FauxAssistantMessageOptions::default()),
    ))]);
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Blocks(vec![
      eukhe_types::pi_ai::UserContentBlock::Text(TextContent::new("look")),
      eukhe_types::pi_ai::UserContentBlock::Image(ImageContent {
        data: "aGk=".to_owned(),
        mime_type: "image/png".to_owned(),
      }),
    ]))],
  )
  .await;
  assert_eq!(message.stop_reason, StopReason::Error);
  let refusal = message.error_message.as_deref().unwrap_or_default();
  assert!(
            refusal.starts_with("This turn attaches images, but the selected model (faux-a/shared-1) does not accept image input.")
                && refusal.contains("Set imageModel in settings.json"),
            "{refusal}"
        );
  assert_eq!(fixture.faux_a.get_pending_response_count(), 1);
}

#[tokio::test]
async fn a_successful_call_resumes_a_parked_session() {
  let fixture = fixture_with(/*text_only*/ false, "other-1");
  let model = fixture.faux_a.get_model();
  fixture
    .runtime
    .inner
    .park
    .lock()
    .unwrap_or_else(poisoned)
    .clone_from(&Some(ParkDocState {
      resume_at_ms: now_millis() + 3_600_000,
      park_count: 1,
      job_id: None,
      provider: Some("faux-a".to_owned()),
      wake_retries: 0,
    }));
  assert!(fixture.runtime.quota_park().is_some());
  fixture
    .faux_a
    .set_responses(vec![FauxResponseStep::Message(Box::new(
      faux_assistant_message("back", FauxAssistantMessageOptions::default()),
    ))]);
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  assert_eq!(message.stop_reason, StopReason::Stop);
  assert_eq!(fixture.runtime.quota_park(), None);
}

fn raw_pending_stream() -> AssistantMessageEventStream {
  let stream = create_assistant_message_event_stream();
  let mut pending = faux_assistant_message("", FauxAssistantMessageOptions::default());
  pending.stop_reason = StopReason::Pending;
  stream.push(AssistantMessageEvent::Error {
    reason: ErrorReason::Error,
    error: pending,
  });
  stream.end(None);
  stream
}

#[tokio::test]
async fn a_raw_pending_terminal_surfaces_as_a_failure() {
  let fixture = fixture(/*text_only*/ false);
  let dispatch: OriginalDispatch = Arc::new(|_, _| raw_pending_stream());
  let events = dispatch_request(
    Arc::clone(&fixture.runtime.inner),
    fixture.faux_a.get_model(),
    TranscriptContext::from_normalized_messages(Vec::new()),
    dispatch,
    CarriedOptions::default(),
    /*simple*/ true,
  )
  .events()
  .collect::<Vec<_>>()
  .await;
  assert!(
    matches!(
      events.as_slice(),
      [AssistantMessageEvent::Error {
        reason: ErrorReason::Error,
        error: AssistantMessage {
          stop_reason: StopReason::Pending,
          ..
        },
      }]
    ),
    "{events:?}"
  );
}

#[tokio::test]
async fn prompt_progress_goes_to_the_wire_and_the_caller() {
  let fixture = fixture(/*text_only*/ false);
  let model = fixture.faux_a.get_model();
  let progress = PromptProgress {
    total: 4_096,
    cache: 1_024,
    processed: 2_048,
    time_ms: 350,
  };
  let dispatch: OriginalDispatch = Arc::new(move |_model, _context| {
    let stream = create_assistant_message_event_stream();
    let message = faux_assistant_message("ok", FauxAssistantMessageOptions::default());
    stream.push(AssistantMessageEvent::Start {
      partial: message.clone().into(),
    });
    stream.push(AssistantMessageEvent::PromptProgress {
      progress,
      partial: message.clone().into(),
    });
    stream.push(AssistantMessageEvent::Done {
      reason: DoneReason::Stop,
      message: message.clone(),
    });
    stream.end(Some(message));
    stream
  });
  let mut events = fixture.runtime.subscribe();
  let kinds: Vec<&str> = dispatch_request(
    Arc::clone(&fixture.runtime.inner),
    model,
    TranscriptContext::from_normalized_messages(vec![user_message(UserContent::Text(
      "hello".to_owned(),
    ))]),
    dispatch,
    CarriedOptions::default(),
    /*simple*/ true,
  )
  .events()
  .map(|event| event.type_name())
  .collect()
  .await;
  assert_eq!(kinds, ["start", "prompt_progress", "done"]);
  assert_eq!(
    events.try_recv().expect("the progress event"),
    ProviderWireEvent::PromptProgress(progress)
  );
  assert!(events.try_recv().is_err());
}

fn two_faux_a_accounts(fixture: &Fixture) {
  std::fs::write(
    fixture
      .dir
      .path()
      .join("agent")
      .join(crate::providers::auth::AUTH_FILE_NAME),
    serde_json::json!({ "faux-a": { "accounts": [
            { "type": "api_key", "key": "sk-aaaa-111111", "identity": "key ...111111" },
            { "type": "api_key", "key": "sk-bbbb-222222", "identity": "key ...222222" },
        ] } })
    .to_string(),
  )
  .expect("auth.json");
}

fn account_switches_cut(fixture: &Fixture) -> Vec<(String, String, String)> {
  fixture
    .runtime
    .account_switches()
    .into_iter()
    .map(|switch| {
      let cause = switch
        .cause
        .split(" holds until ")
        .next()
        .unwrap_or_default()
        .to_owned();
      (switch.provider, switch.to, cause)
    })
    .collect()
}

#[tokio::test]
async fn a_limited_account_hands_the_request_to_its_sibling() {
  let fixture = fixture_set(/*text_only*/ false, "solo-1", &two_configured_models());
  two_faux_a_accounts(&fixture);
  let model = fixture.faux_a.get_model();
  fixture.faux_a.set_responses(vec![
    quota_step(3_600_000),
    FauxResponseStep::Message(Box::new(faux_assistant_message(
      "sibling answer",
      FauxAssistantMessageOptions::default(),
    ))),
  ]);
  fixture
    .faux_b
    .set_responses(vec![FauxResponseStep::Message(Box::new(
      faux_assistant_message("other model", FauxAssistantMessageOptions::default()),
    ))]);
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  assert_eq!(
    (
      message.provider.as_str(),
      answer_text(&message),
      account_switches_cut(&fixture),
      fixture.runtime.model_moves(),
      fixture.runtime.pinned_accounts().get("faux-a").cloned(),
    ),
    (
      "faux-a",
      "sibling answer".to_owned(),
      vec![(
        "faux-a".to_owned(),
        "key ...222222".to_owned(),
        "the usage limit of key ...111111".to_owned()
      )],
      Vec::new(),
      Some("key ...222222".to_owned()),
    )
  );
}

#[tokio::test]
async fn every_account_limited_hands_the_request_to_the_model_fallback() {
  let fixture = fixture_set(/*text_only*/ false, "solo-1", &two_configured_models());
  two_faux_a_accounts(&fixture);
  let model = fixture.faux_a.get_model();
  fixture
    .faux_a
    .set_responses(vec![quota_step(3_600_000), quota_step(7_200_000)]);
  fixture
    .faux_b
    .set_responses(vec![FauxResponseStep::Message(Box::new(
      faux_assistant_message("fallback answer", FauxAssistantMessageOptions::default()),
    ))]);
  let message = drive(
    &fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  let moves: Vec<(String, String, bool)> = fixture
    .runtime
    .model_moves()
    .into_iter()
    .map(|moved| {
      let quota = moved
        .reason
        .starts_with("the usage limit of faux-a holds until ");
      (moved.from, moved.to, quota)
    })
    .collect();
  assert_eq!(
    (
      message.provider.as_str(),
      answer_text(&message),
      account_switches_cut(&fixture),
      moves,
    ),
    (
      "faux-b",
      "fallback answer".to_owned(),
      vec![(
        "faux-a".to_owned(),
        "key ...222222".to_owned(),
        "the usage limit of key ...111111".to_owned()
      )],
      vec![(
        "faux-a/shared-1".to_owned(),
        "faux-b/solo-1".to_owned(),
        true
      )],
    )
  );
}

const CODEX_UNSUPPORTED: &str = "Modelo no disponible en esta cuenta.";

fn unsupported_message() -> AssistantMessage {
  let mut message = faux_assistant_message("", FauxAssistantMessageOptions::default());
  message.stop_reason = StopReason::Error;
  message.error_message = Some(CODEX_UNSUPPORTED.to_owned());
  message.diagnostics = Some(vec![AssistantMessageDiagnostic {
    kind: DiagnosticKind::ProviderStreamFailure,
    error: None,
    details: Some(JsonObject::from_iter([
      ("kind".to_owned(), "invalid_request".into()),
      ("providerErrorType".to_owned(), "model_not_supported".into()),
      ("status".to_owned(), 400.into()),
    ])),
  }]);
  message
}

#[path = "provider_astra_tests.rs"]
mod astra;
