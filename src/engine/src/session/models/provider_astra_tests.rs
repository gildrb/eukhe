use super::*;
use eukhe_types::pi_ai::{StreamFailureKind, ThinkingLevel, ToolChoice};

const CODEX: &str = "openai-codex";
const ASTRA: &str = "openai-codex/gpt-6.3-astra";
const FALLBACK: &str = "faux-a/shared-1";
const FIRST: &str = "a@example.invalid";
const SECOND: &str = "b@example.invalid";

#[derive(Debug)]
struct Attempt {
  key: Option<String>,
  reasoning: Option<ThinkingLevel>,
  tool_choice: Option<ToolChoice>,
  max_tokens: Option<u64>,
  max_retries: Option<u32>,
}

#[derive(Default)]
struct SubscriptionOAuth {
  refreshes: Mutex<Vec<String>>,
}

impl OAuthAuth for SubscriptionOAuth {
  fn name(&self) -> &'static str {
    CODEX
  }

  fn login(
    &self,
    _interaction: ProviderAuthInteraction,
    _options: Option<LoginOptions>,
  ) -> BoxFuture<'_, Result<OAuthCredential, Thrown>> {
    Box::pin(async { Ok(oauth_login(SECOND)) })
  }

  fn refresh(
    &self,
    credential: OAuthCredential,
    _signal: AbortSignal,
  ) -> BoxFuture<'_, Result<OAuthCredential, Thrown>> {
    let account = eukhe_ai::auth::oauth::oauth_identity(CODEX, &credential);
    self
      .refreshes
      .lock()
      .unwrap_or_else(poisoned)
      .push(credential.refresh);
    Box::pin(async move { Ok(oauth_login(&account)) })
  }
}

struct Subscription {
  fixture: Fixture,
  oauth: Arc<SubscriptionOAuth>,
  attempts: Arc<Mutex<Vec<Attempt>>>,
}

fn answer() -> FauxResponseStep {
  faux_assistant_message("done", FauxAssistantMessageOptions::default()).into()
}

impl Subscription {
  fn new(logins: &[OAuthCredential], responses: Vec<FauxResponseStep>) -> Self {
    let mut definition = FauxModelDefinition::new("gpt-6.3-astra");
    definition.reasoning = Some(true);
    let mut codex = faux_model(CODEX, definition);
    let oauth = Arc::new(SubscriptionOAuth::default());
    codex.provider.auth = eukhe_ai::auth::ProviderAuth {
      api_key: None,
      oauth: Some(oauth.clone()),
    };
    let attempts = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&attempts);
    let send = codex.provider.stream_simple;
    codex.provider.stream_simple = Arc::new(move |model, context, options| {
      record.lock().unwrap_or_else(poisoned).push(Attempt {
        key: options.stream.request.api_key.clone(),
        reasoning: options.reasoning,
        tool_choice: options.tool_choice.clone(),
        max_tokens: options.stream.max_tokens,
        max_retries: options.stream.request.max_retries,
      });
      send(model, context, options)
    });
    codex.set_responses(responses);
    let fixture = fixture_wired(
      false,
      codex,
      &serde_json::json!({"enabledModels": [ASTRA, FALLBACK], "retry": {"maxRetries": 0}}),
      None,
    );
    std::fs::write(
      fixture
        .dir
        .path()
        .join("agent")
        .join(crate::providers::auth::AUTH_FILE_NAME),
      serde_json::json!({(CODEX): {"accounts": logins}}).to_string(),
    )
    .expect("synthetic subscription logins");
    fixture.faux_a.set_responses(vec![answer(), answer()]);
    Self {
      fixture,
      oauth,
      attempts,
    }
  }

  async fn turn(&self, expected_model: &str) {
    let options = SimpleStreamOptions {
      reasoning: Some(ThinkingLevel::Xhigh),
      tool_choice: Some(ToolChoice::None),
      stream: StreamOptions {
        max_tokens: Some(768),
        request: ProviderRequestOptions {
          max_retries: Some(2),
          ..ProviderRequestOptions::default()
        },
        ..StreamOptions::default()
      },
      ..SimpleStreamOptions::default()
    };
    let model = self.fixture.faux_b.get_model();
    let response = self.fixture.models.complete_simple(
      &model,
      PiContext {
        messages: vec![user_message(UserContent::Text("hello".to_owned()))],
        ..PiContext::default()
      },
      options.into(),
    );
    let message = tokio::time::timeout(Duration::from_secs(5), response)
      .await
      .expect("account selection must terminate");
    assert_eq!(message.stop_reason, StopReason::Stop, "{message:?}");
    assert_eq!(
      format!("{}/{}", message.provider, message.model),
      expected_model
    );
    assert_eq!(answer_text(&message), "done");
  }

  fn assert_only_refresh(&self, account: &str) {
    let refreshes = self.oauth.refreshes.lock().unwrap_or_else(poisoned);
    assert_eq!(refreshes.as_slice(), [format!("rt-{account}")]);
  }

  fn assert_attempts(&self, accounts: &[&str]) {
    let attempts = self.attempts.lock().unwrap_or_else(poisoned);
    assert_eq!(attempts.len(), accounts.len(), "{attempts:?}");
    for (attempt, account) in attempts.iter().zip(accounts) {
      assert_eq!(attempt.key.as_ref(), Some(&format!("at-{account}")));
      assert_eq!(attempt.reasoning, Some(ThinkingLevel::Xhigh));
      assert_eq!(attempt.tool_choice, Some(ToolChoice::None));
      assert_eq!(attempt.max_tokens, Some(768));
      assert_eq!(attempt.max_retries, Some(2));
    }
  }
}

#[tokio::test]
async fn unsupported_subscription_refreshes_another_login_without_changing_models() {
  let mut second = oauth_login(SECOND);
  second.expires = 0.0;
  let session = Subscription::new(
    &[oauth_login(FIRST), second],
    vec![unsupported_message().into(), answer(), answer()],
  );
  let runtime = &session.fixture.runtime;
  let mut events = runtime.subscribe();
  session.turn(ASTRA).await;
  session.assert_attempts(&[FIRST, SECOND]);
  session.turn(ASTRA).await;
  session.assert_attempts(&[FIRST, SECOND, SECOND]);
  session.assert_only_refresh(SECOND);
  assert!(
    matches!(runtime.account_switches().as_slice(), [switch] if switch.provider == CODEX && switch.to == SECOND)
  );
  assert_eq!(runtime.model_moves(), Vec::<ModelMove>::new());
  assert_eq!(session.fixture.faux_a.state().call_count, 0);
  assert!(matches!(
    events.try_recv(),
    Err(broadcast::error::TryRecvError::Empty)
  ));
}

#[tokio::test]
async fn auth_rejection_after_an_astra_switch_renews_only_the_serving_login() {
  let mut second = oauth_login(SECOND);
  second.access = "at-stale-b".to_owned();

  let rejected = |reason: &str| {
    faux_assistant_message(
      Vec::new(),
      FauxAssistantMessageOptions {
        stop_reason: Some(StopReason::Error),
        error_message: Some(reason.to_owned()),
        ..FauxAssistantMessageOptions::default()
      },
    )
  };
  let mut unauthorized = rejected("Unauthorized");
  let mut details = JsonObject::new();
  details.insert(
    "kind".to_owned(),
    serde_json::json!(StreamFailureKind::Auth),
  );
  unauthorized.diagnostics = Some(vec![AssistantMessageDiagnostic {
    kind: DiagnosticKind::ProviderStreamFailure,
    error: None,
    details: Some(details),
  }]);
  let session = Subscription::new(
    &[oauth_login(FIRST), second],
    vec![unsupported_message().into(), unauthorized.into(), answer()],
  );
  session.turn(ASTRA).await;
  session.assert_attempts(&[FIRST, "stale-b", SECOND]);
  session.assert_only_refresh(SECOND);
  assert_eq!(session.fixture.faux_a.state().call_count, 0);
}

#[tokio::test]
async fn selecting_astra_during_fallback_prevents_sticky_replacement() {
  let session = Subscription::new(
    &[oauth_login(FIRST)],
    vec![unsupported_message().into(), answer()],
  );
  let runtime = Arc::downgrade(&session.fixture.runtime);
  session
    .fixture
    .faux_a
    .set_responses(vec![FauxResponseStep::factory(move |_, _, _, _| {
      runtime
        .upgrade()
        .expect("live session")
        .reset_model_failover();
      Ok(faux_assistant_message(
        "done",
        FauxAssistantMessageOptions::default(),
      ))
    })]);
  session.turn(FALLBACK).await;
  session.turn(ASTRA).await;
  session.assert_attempts(&[FIRST, FIRST]);
}

#[tokio::test]
async fn a_concurrent_pin_change_cannot_pass_the_rejection_to_the_other_login() {
  let session = Subscription::new(&[oauth_login(FIRST), oauth_login(SECOND)], Vec::new());
  let book = Arc::clone(&session.fixture.runtime.inner.accounts);
  session.fixture.faux_b.set_responses(vec![
    FauxResponseStep::factory(move |_, _, _, _| {
      book.pin(CODEX, SECOND);
      Ok(unsupported_message())
    }),
    answer(),
  ]);
  session.turn(ASTRA).await;
  session.assert_attempts(&[FIRST, SECOND]);
}

#[tokio::test]
async fn unsupported_on_every_login_stays_on_the_configured_model_until_reset() {
  for accounts in [&[FIRST][..], &[FIRST, SECOND][..]] {
    let logins: Vec<_> = accounts.iter().map(|email| oauth_login(email)).collect();
    let mut steps = vec![FauxResponseStep::from(unsupported_message()); accounts.len()];
    steps.push(answer());
    let session = Subscription::new(&logins, steps);
    let runtime = &session.fixture.runtime;
    let mut events = runtime.subscribe();
    session.turn(FALLBACK).await;
    session.assert_attempts(accounts);
    assert!(
      matches!(events.try_recv(), Ok(ProviderWireEvent::AutoRetryStart { backup_model, .. }) if backup_model == FALLBACK)
    );
    assert!(matches!(
      events.try_recv(),
      Ok(ProviderWireEvent::AutoRetryEnd {
        success: true,
        restored_model: None,
        ..
      })
    ));
    session.turn(FALLBACK).await;
    session.assert_attempts(accounts);
    assert!(matches!(
      events.try_recv(),
      Err(broadcast::error::TryRecvError::Empty)
    ));
    assert!(
      matches!(runtime.model_moves().as_slice(), [moved] if moved.from == ASTRA && moved.to == FALLBACK)
    );
    runtime.reset_model_failover();
    session.turn(ASTRA).await;
  }
}

#[tokio::test]
async fn quoted_refusal_neither_rejects_the_account_nor_pins_a_backup() {
  let quote = "Invalid input: The 'gpt-6.3-astra' model is not supported when using Codex with a ChatGPT account.";
  let session = Subscription::new(
    &[oauth_login(FIRST), oauth_login(SECOND)],
    vec![error_step(quote), answer()],
  );
  let model = session.fixture.faux_b.get_model();
  let failure = drive(
    &session.fixture.models,
    &model,
    vec![user_message(UserContent::Text("hello".to_owned()))],
  )
  .await;
  assert_eq!(failure.error_message.as_deref(), Some(quote));
  assert_eq!(session.fixture.faux_a.state().call_count, 0);
  assert_eq!(session.fixture.runtime.account_switches(), []);
  session.turn(ASTRA).await;
}

#[tokio::test]
async fn temporary_outage_reprobes_the_requested_model_next_turn() {
  let session = Subscription::new(
    &[oauth_login(FIRST), oauth_login(SECOND)],
    vec![error_step("503 Service Unavailable"), answer()],
  );
  session.turn(FALLBACK).await;
  session.turn(ASTRA).await;
  session.assert_attempts(&[FIRST, FIRST]);
}

#[tokio::test]
async fn mixed_rejections_do_not_cycle_back_to_an_exhausted_account() {
  let expired =
    || FauxResponseStep::factory(|_, _, _, model| Ok(login_failed_message(model, "invalid_grant")));
  let unsupported = || unsupported_message().into();
  let limited = || quota_step(3_600_000);
  for steps in [
    vec![unsupported(), expired()],
    vec![unsupported(), limited()],
    vec![expired(), unsupported()],
    vec![limited(), unsupported()],
    vec![expired(), limited()],
  ] {
    let session = Subscription::new(&[oauth_login(FIRST), oauth_login(SECOND)], steps);
    session.turn(FALLBACK).await;
    session.assert_attempts(&[FIRST, SECOND]);
  }
}
