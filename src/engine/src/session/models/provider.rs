mod request;

use crate::orchestration::cron::JobSource;
use eukhe_ai::api::lazy::lazy_stream;
use eukhe_ai::api::{StreamFn, StreamSimpleFn};
use eukhe_ai::auth::{
  AuthOperationOptions, AuthResolutionOverrides, LoginOptions, ModelAuth, OAuthAuth,
  OAuthCredential, ProviderAuthInteraction,
};
use eukhe_ai::models::Models;
use eukhe_ai::quota::QuotaBoard;
use eukhe_ai::types::{
  ProviderRequestOptions, ProviderStreamOptions, RequestAccount, SimpleStreamOptions, StreamOptions,
};
use eukhe_ai::utils::diagnostics::Thrown;
use eukhe_ai::utils::event_stream::{
  create_assistant_message_event_stream, AssistantMessageEventStream, StreamCancellation,
  WeakAssistantMessageEventStream,
};
use eukhe_ai::utils::retry::{is_retryable_assistant_error, QUOTA_PARK_DIAGNOSTIC};
use eukhe_ai::utils::stream_idle::StreamClock;
use eukhe_chord::context::AbortSignal;
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_chord::json::from_json;
use eukhe_durable::harness::generation::IDEMPOTENCY_KEY_HEADER;
use eukhe_durable::harness::types::InputSubmissionDraft;
use eukhe_durable::session::{SessionResult, Tx};
use eukhe_durable::types::{ConversationId, TypedEntryDraft};
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::{
  AssistantMessage, AssistantMessageDiagnostic, AssistantMessageEvent, DiagnosticKind, ErrorReason,
  Message, Modality, Model, PromptProgress, ProviderId, StopReason, ToolChoice, TranscriptContext,
  Usage, UserContent, UserContentBlock,
};
use futures::future::BoxFuture;
use futures::FutureExt;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast;

use eukhe_bend::rules::fallback::Why;
use eukhe_bend::rules::transmission::{self, Facts as Transmission};

use super::accounts::{AccountBook, AccountFailure, AccountRoute, AccountStep};
use super::backups;
use super::failover::{model_reference, next_switch, ProviderFailoverPolicy};
use super::fallback::{self, Step};
use super::image_route::{self, ImageRoute};
use super::park::{
  is_quota_block_failure, park_entry_data, provider_park_decision,
  quota_already_parked_final_error, quota_failure_reset_ms, quota_parked_final_error,
  resume_entry_data, NoParkReason, ParkDocState, ParkWake, ParkedWait, ProviderParkDecision,
  ProviderParkPolicy, DEFAULT_PROVIDER_PARK_POLICY, PARK_DOC, PROVIDER_QUOTA_PARK_ENTRY,
  PROVIDER_QUOTA_RESUME_ENTRY, QUOTA_RESUME_CRON_LABEL, QUOTA_RESUME_MARKER_TEXT,
};
use super::timing::{self, RequestTiming};
use super::{ProviderStream, MODEL_BACKUP_SWITCH_CUSTOM_TYPE};
use crate::execution::rlm::now_millis;
use crate::orchestration::autonomous::write_doc;
use crate::orchestration::cron::rlm_heartbeat::{RlmHeartbeatMutation, SessionBinding};
use crate::orchestration::cron::store::{AgentCronJobStore, CreateAgentCronJobInput};
use crate::orchestration::cron::{AgentCronJob, JobStatus};
use crate::providers::models::resolver::alternate_providers;
use crate::resources::settings::SettingsManager;
use crate::session::context::compaction::auxiliary_model::show_notice_row;
use crate::session::HostDeps;
use crate::storage::entries::{CustomStateData, CUSTOM_STATE_ENTRY};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderWireEvent {
  AutoRetryStart {
    attempt: u32,
    max_attempts: u32,
    delay_ms: u64,
    error_message: String,
    backup_model: String,
  },
  AutoRetryEnd {
    success: bool,
    attempt: u32,
    final_error: Option<String>,
    restored_model: Option<String>,
  },
  PromptProgress(PromptProgress),
}

type OriginalDispatch =
  Arc<dyn Fn(&Model, &TranscriptContext) -> AssistantMessageEventStream + Send + Sync>;

type BoundDispatch = Arc<
  dyn Fn(&Model, &TranscriptContext, Option<ProviderRequestOptions>) -> AssistantMessageEventStream
    + Send
    + Sync,
>;

#[derive(Clone, Default)]
struct CarriedOptions {
  signal: Option<AbortSignal>,
  stream_clock: Option<StreamClock>,
  account: RequestAccount,
  no_tools: bool,
  launch: Option<(String, Option<u32>)>,
  bound: Option<BoundDispatch>,
}

impl CarriedOptions {
  fn of(request: &ProviderRequestOptions) -> Self {
    Self {
      signal: request.signal.clone(),
      stream_clock: request.stream_clock.clone(),
      account: request.account.clone(),
      no_tools: false,
      launch: request
        .headers
        .as_ref()
        .and_then(|headers| headers.get(IDEMPOTENCY_KEY_HEADER))
        .and_then(Option::as_ref)
        .map(|key| (key.clone(), request.max_retries)),
      bound: None,
    }
  }

  fn alternate(&self) -> Self {
    Self {
      signal: self.signal.clone(),
      stream_clock: self.stream_clock.clone(),
      no_tools: self.no_tools,
      launch: self.launch.clone(),
      ..Self::default()
    }
  }
}

fn send_private(
  settings: &Arc<crate::session::EukheSettings>,
  privacy: &eukhe_ai::privacy::TokenMap,
  model: &Model,
  context: &TranscriptContext,
  send: impl FnOnce(&TranscriptContext) -> AssistantMessageEventStream,
) -> AssistantMessageEventStream {
  let manager = settings.manager();
  if !manager.get_privacy_anonymize_remote() || eukhe_ai::privacy::is_local(&model.base_url) {
    return send(context);
  }
  let scrubber = eukhe_ai::privacy::Scrubber::new(&manager.get_privacy_terms(), privacy.clone());
  let outbound =
    TranscriptContext::from_normalized_messages(scrubber.scrub_messages_ref(context.messages()));
  privacy.restore_stream(send(&outbound))
}

pub struct ProviderRuntime {
  inner: Arc<Inner>,
}

struct Inner {
  models: Models,
  deps: Arc<HostDeps>,
  events: broadcast::Sender<ProviderWireEvent>,
  park: Mutex<Option<ParkDocState>>,
  timing: Arc<timing::RequestTimingWiring>,
  originals: Mutex<HashMap<String, (StreamFn, StreamSimpleFn)>>,
  privacy: eukhe_ai::privacy::TokenMap,
  failures: Mutex<HashMap<String, u64>>,
  logins: LoginFailures,
  dead_logins: DeadLogins,
  moves: Mutex<Vec<ModelMove>>,
  accounts: Arc<AccountBook>,
  switches: Mutex<Vec<AccountSwitch>>,
  routing_epoch: AtomicU64,
  backup_serving: Mutex<HashMap<String, Model>>,
  parked_models: Mutex<HashMap<String, String>>,
}

type LoginKey = (String, String);
type LoginFailures = Arc<Mutex<HashMap<LoginKey, String>>>;

type DeadLogins = Arc<Mutex<HashMap<LoginKey, DeadLogin>>>;

#[derive(Clone)]
struct DeadLogin {
  error: String,
  moved_to: Model,
}

fn provider_dead_login(inner: &Inner, provider: &ProviderId) -> Option<DeadLogin> {
  let provider = provider.as_str();
  if inner.dead_logins.lock().unwrap_or_else(poisoned).is_empty() {
    return None;
  }
  let accounts = inner.accounts.accounts(provider);
  let current = inner.accounts.current_identity(provider, &accounts);
  let dead = inner.dead_logins.lock().unwrap_or_else(poisoned);
  let is_dead = |identity: &str| dead.contains_key(&(provider.to_owned(), identity.to_owned()));
  let every = if accounts.is_empty() {
    is_dead(&current)
  } else {
    accounts.iter().all(|account| is_dead(&account.identity))
  };
  if !every {
    return None;
  }
  dead.get(&(provider.to_owned(), current)).cloned()
}

fn mark_dead_login(inner: &Inner, provider: &ProviderId, dead: &DeadLogin) {
  let provider = provider.as_str();
  let accounts = inner.accounts.accounts(provider);
  let mut identities = vec![inner.accounts.current_identity(provider, &accounts)];
  identities.extend(
    accounts
      .into_iter()
      .map(|account| account.identity)
      .filter(|identity| inner.accounts.is_dead(provider, identity)),
  );
  let mut dead_logins = inner.dead_logins.lock().unwrap_or_else(poisoned);
  for identity in identities {
    dead_logins.insert((provider.to_owned(), identity), dead.clone());
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelMove {
  pub from: String,
  pub to: String,
  pub reason: String,
}

impl ModelMove {
  #[must_use]
  pub fn text(&self) -> String {
    format!("moved from {} to {}: {}", self.from, self.to, self.reason)
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountSwitch {
  pub provider: String,
  pub to: String,
  pub cause: String,
}

impl AccountSwitch {
  #[must_use]
  pub fn text(&self) -> String {
    format!("switched to account {}: {}", self.to, self.cause)
  }
}

impl ProviderRuntime {
  #[must_use]
  pub fn install(
    models: &Models,
    deps: &Arc<HostDeps>,
    accounts: Arc<AccountBook>,
  ) -> Arc<ProviderRuntime> {
    let (events, _) = broadcast::channel(64);
    let runtime = Arc::new(ProviderRuntime {
      inner: Arc::new(Inner {
        models: models.clone(),
        deps: Arc::clone(deps),
        events,
        park: Mutex::new(None),
        timing: Arc::new(timing::RequestTimingWiring::new(&deps.agent_dir)),
        originals: Mutex::new(HashMap::new()),
        privacy: eukhe_ai::privacy::TokenMap::default(),
        failures: Mutex::new(HashMap::new()),
        logins: Arc::new(Mutex::new(HashMap::new())),
        dead_logins: Arc::new(Mutex::new(HashMap::new())),
        moves: Mutex::new(Vec::new()),
        accounts,
        switches: Mutex::new(Vec::new()),
        routing_epoch: AtomicU64::new(0),
        backup_serving: Mutex::new(HashMap::new()),
        parked_models: Mutex::new(HashMap::new()),
      }),
    });
    let weak = Arc::downgrade(&runtime.inner);
    for provider in models.get_providers() {
      let mut provider = (*provider).clone();
      let original_stream = Arc::clone(&provider.stream);
      let original_simple = Arc::clone(&provider.stream_simple);
      runtime
        .inner
        .originals
        .lock()
        .unwrap_or_else(poisoned)
        .insert(
          provider.id.clone(),
          (Arc::clone(&original_stream), Arc::clone(&original_simple)),
        );
      provider.stream = wrapped_stream(
        &runtime.inner,
        original_stream,
        |options| &mut options.stream.request,
        |_| false,
        /*simple*/ false,
      );
      provider.stream_simple = wrapped_stream(
        &runtime.inner,
        original_simple,
        |options| &mut options.stream.request,
        |options| matches!(options.tool_choice, Some(ToolChoice::None)),
        /*simple*/ true,
      );
      provider.auth.oauth = provider
        .auth
        .oauth
        .take()
        .map(|oauth| -> Arc<dyn OAuthAuth> {
          Arc::new(LoginWatch {
            oauth,
            provider: provider.id.clone(),
            logins: Arc::clone(&runtime.inner.logins),
            dead: Arc::clone(&runtime.inner.dead_logins),
            accounts: Arc::clone(&runtime.inner.accounts),
            runtime: weak.clone(),
          })
        });
      models.set_provider(provider);
    }
    let _first_install_wins = deps.provider_runtime.set(Arc::clone(&runtime));
    let service = Arc::clone(&runtime.inner);
    deps.add_service(Box::new(move |opened| {
      let inner = Arc::clone(&service);
      async move {
        restore_park(&inner, opened.root.id()).await;
        Ok(None)
      }
      .boxed()
    }));
    runtime
  }

  #[must_use]
  pub fn subscribe(&self) -> broadcast::Receiver<ProviderWireEvent> {
    self.inner.events.subscribe()
  }

  #[must_use]
  pub fn quota_park(&self) -> Option<ParkDocState> {
    self.inner.park.lock().unwrap_or_else(poisoned).clone()
  }

  #[must_use]
  pub fn model_moves(&self) -> Vec<ModelMove> {
    self.inner.moves.lock().unwrap_or_else(poisoned).clone()
  }

  #[must_use]
  pub fn account_switches(&self) -> Vec<AccountSwitch> {
    self.inner.switches.lock().unwrap_or_else(poisoned).clone()
  }

  pub fn reset_model_failover(&self) {
    self
      .inner
      .deps
      .explicit_model
      .store(true, std::sync::atomic::Ordering::Relaxed);
    self.inner.routing_epoch.fetch_add(1, Ordering::Relaxed);
    self
      .inner
      .backup_serving
      .lock()
      .unwrap_or_else(poisoned)
      .clear();
    self
      .inner
      .parked_models
      .lock()
      .unwrap_or_else(poisoned)
      .clear();
  }

  #[must_use]
  pub fn pinned_accounts(&self) -> std::collections::BTreeMap<String, String> {
    self.inner.accounts.pins()
  }

  #[must_use]
  pub fn switch_report(&self) -> Vec<String> {
    self
      .account_switches()
      .iter()
      .map(AccountSwitch::text)
      .chain(self.model_moves().iter().map(ModelMove::text))
      .collect()
  }

  pub async fn wake_park(&self) {
    if self.inner.park.lock().unwrap_or_else(poisoned).is_none() {
      return;
    }
    clear_park(&self.inner, "wake").await;
    submit_resume_marker(&self.inner).await;
  }
}

struct LoginWatch {
  oauth: Arc<dyn OAuthAuth>,
  provider: String,
  logins: LoginFailures,
  dead: DeadLogins,
  accounts: Arc<AccountBook>,
  runtime: std::sync::Weak<Inner>,
}

impl LoginWatch {
  fn record_login_failure(&self, account: LoginKey, error: String) {
    self
      .logins
      .lock()
      .unwrap_or_else(poisoned)
      .insert(account, error);
  }

  fn clear_login_failure(&self, account: &LoginKey) {
    self.logins.lock().unwrap_or_else(poisoned).remove(account);
  }
}

impl OAuthAuth for LoginWatch {
  fn name(&self) -> &str {
    self.oauth.name()
  }

  fn is_subscription(&self) -> Option<bool> {
    self.oauth.is_subscription()
  }

  fn login_label(&self) -> Option<&str> {
    self.oauth.login_label()
  }

  fn login(
    &self,
    interaction: ProviderAuthInteraction,
    options: Option<LoginOptions>,
  ) -> BoxFuture<'_, Result<OAuthCredential, Thrown>> {
    Box::pin(async move {
      let credential = self.oauth.login(interaction, options).await?;
      let identity = eukhe_ai::auth::oauth::oauth_identity(&self.provider, &credential);
      self.accounts.revive(&self.provider, &identity);
      if let Some(runtime) = self.runtime.upgrade() {
        runtime.routing_epoch.fetch_add(1, Ordering::Relaxed);
        let keep = |reference: &str| {
          reference
            .split_once('/')
            .is_none_or(|(provider, _)| provider != self.provider)
        };
        runtime
          .backup_serving
          .lock()
          .unwrap_or_else(poisoned)
          .retain(|key, _| keep(key));
        runtime
          .parked_models
          .lock()
          .unwrap_or_else(poisoned)
          .retain(|key, _| keep(key));
      }
      let account = (self.provider.clone(), identity);
      self.dead.lock().unwrap_or_else(poisoned).remove(&account);
      self.clear_login_failure(&account);
      Ok(credential)
    })
  }

  fn refresh(
    &self,
    credential: OAuthCredential,
    signal: AbortSignal,
  ) -> BoxFuture<'_, Result<OAuthCredential, Thrown>> {
    Box::pin(async move {
      let account = (
        self.provider.clone(),
        self.accounts.oauth_identity(&self.provider, &credential),
      );
      let dead = self
        .dead
        .lock()
        .unwrap_or_else(poisoned)
        .get(&account)
        .map(|dead| dead.error.clone());
      if let Some(error) = dead {
        self.record_login_failure(account, error);
        return Ok(credential);
      }
      match self.oauth.refresh(credential.clone(), signal.clone()).await {
        Ok(refreshed) => {
          self.clear_login_failure(&account);
          Ok(refreshed)
        }
        Err(error) if signal.aborted() => Err(error),
        Err(error) => {
          self.record_login_failure(
            account,
            format!("OAuth refresh failed for {}: {error}", self.provider),
          );
          Ok(credential)
        }
      }
    })
  }

  fn to_auth<'a>(
    &'a self,
    credential: &'a OAuthCredential,
  ) -> BoxFuture<'a, Result<ModelAuth, Thrown>> {
    self.oauth.to_auth(credential)
  }
}

fn take_login_failure(
  logins: &LoginFailures,
  provider: &ProviderId,
  account: &RequestAccount,
) -> Option<String> {
  let mut logins = logins.lock().unwrap_or_else(poisoned);
  let key = logins
    .keys()
    .find(|(name, identity)| {
      name == provider.as_str()
        && match account {
          RequestAccount::Stored(bound) => identity == bound.as_ref(),
          RequestAccount::Untracked => true,
          RequestAccount::Explicit => false,
        }
    })?
    .clone();
  logins.remove(&key)
}

fn login_failed_stream(model: &Model, error: &str) -> AssistantMessageEventStream {
  let out = create_assistant_message_event_stream();
  finish_error(
    &out.downgrade(),
    ErrorReason::Error,
    login_failed_message(model, error),
  );
  out
}

fn login_failed_message(model: &Model, error: &str) -> AssistantMessage {
  let mut message = terminal_message(model, StopReason::Error, Some(error.to_owned()));
  message.diagnostics = Some(vec![AssistantMessageDiagnostic {
    kind: DiagnosticKind::LoginExpired,
    error: None,
    details: None,
  }]);
  message
}

fn poisoned<T>(error: std::sync::PoisonError<T>) -> T {
  error.into_inner()
}

fn wrapped_stream<Options: Clone + Send + Sync + 'static>(
  inner: &Arc<Inner>,
  original: ProviderStream<Options>,
  request: fn(&mut Options) -> &mut ProviderRequestOptions,
  no_tools: fn(&Options) -> bool,
  simple: bool,
) -> ProviderStream<Options> {
  let weak = Arc::downgrade(inner);
  Arc::new(move |model, context, mut options| {
    let Some(inner) = weak.upgrade() else {
      return original(model, context, options);
    };
    let mut carried = CarriedOptions::of(request(&mut options));
    carried.no_tools = no_tools(&options);
    let original = Arc::clone(&original);
    let bound: BoundDispatch = Arc::new(move |model, context, replacement| {
      let mut attempt = options.clone();
      if let Some(next) = replacement {
        let initial = request(&mut attempt);
        initial.account = next.account;
        initial.api_key = next.api_key;
        initial.headers = next.headers;
        initial.env = next.env;
        initial.signal = next.signal;
      }
      original(model, context, attempt)
    });
    carried.bound = Some(Arc::clone(&bound));
    let settings = Arc::clone(&inner.deps.settings);
    let privacy = inner.privacy.clone();
    let dispatch: OriginalDispatch = Arc::new(move |model, context| {
      send_private(&settings, &privacy, model, context, |context| {
        bound(model, context, None)
      })
    });
    dispatch_request(
      inner,
      model.clone(),
      context.clone(),
      dispatch,
      carried,
      simple,
    )
  })
}

fn dispatch_request(
  inner: Arc<Inner>,
  model: Model,
  context: TranscriptContext,
  original: OriginalDispatch,
  mut carried: CarriedOptions,
  simple: bool,
) -> AssistantMessageEventStream {
  let out = create_assistant_message_event_stream();
  let output = out.downgrade();
  let closed = output.clone();
  let cancellation = StreamCancellation::new(carried.signal.take());
  carried.signal = Some(cancellation.signal().clone());
  tokio::spawn(async move {
    let work = request::run_request(inner, model, context, original, carried, simple, output);
    tokio::pin!(work);
    tokio::select! {
      biased;
      () = closed.closed() => {
        cancellation.cancel();
        work.await;
      }
      () = &mut work => {},
    }
  });
  out
}

struct Transport {
  stream: StreamFn,
  stream_simple: StreamSimpleFn,
  simple: bool,
}

impl Transport {
  fn send(
    &self,
    model: &Model,
    context: &TranscriptContext,
    mut request: ProviderRequestOptions,
    carried: &CarriedOptions,
  ) -> AssistantMessageEventStream {
    if let Some((key, max_retries)) = &carried.launch {
      request.max_retries = *max_retries;
      request
        .headers
        .get_or_insert_with(Default::default)
        .insert(IDEMPOTENCY_KEY_HEADER.to_owned(), Some(key.clone()));
    }
    if let Some(bound) = &carried.bound {
      return bound(model, context, Some(request));
    }
    let stream = StreamOptions {
      request,
      ..StreamOptions::default()
    };
    if self.simple {
      (self.stream_simple)(
        model,
        context,
        SimpleStreamOptions {
          stream,
          tool_choice: carried.no_tools.then_some(ToolChoice::None),
          ..SimpleStreamOptions::default()
        },
      )
    } else {
      (self.stream)(
        model,
        context,
        ProviderStreamOptions {
          stream,
          ..ProviderStreamOptions::default()
        },
      )
    }
  }
}

fn original_dispatch(
  inner: &Inner,
  model: &Model,
  carried: CarriedOptions,
  simple: bool,
) -> OriginalDispatch {
  let original = inner
    .originals
    .lock()
    .unwrap_or_else(poisoned)
    .get(model.provider.as_str())
    .cloned();
  let models = match &carried.account {
    RequestAccount::Stored(identity) => inner.accounts.bind(&inner.models, Arc::clone(identity)),
    RequestAccount::Untracked | RequestAccount::Explicit => inner.models.clone(),
  };
  let settings = Arc::clone(&inner.deps.settings);
  let privacy = inner.privacy.clone();
  let logins = Arc::clone(&inner.logins);
  Arc::new(move |model: &Model, context: &TranscriptContext| {
    let Some((stream, stream_simple)) = original.clone() else {
      let out = create_assistant_message_event_stream();
      finish_error(
        &out.downgrade(),
        ErrorReason::Error,
        terminal_message(
          model,
          StopReason::Error,
          Some(format!("No transport for provider: {}", model.provider)),
        ),
      );
      return out;
    };
    let models = models.clone();
    let carried = carried.clone();
    let settings = Arc::clone(&settings);
    let privacy = privacy.clone();
    let logins = Arc::clone(&logins);
    let (mut request_model, context) = (model.clone(), context.clone());
    lazy_stream(model, async move {
      let transport = Transport {
        stream,
        stream_simple,
        simple,
      };
      let issue = |model: &Model, request: ProviderRequestOptions| {
        if let Some(error) = take_login_failure(&logins, &model.provider, &request.account) {
          return login_failed_stream(model, &error);
        }
        send_private(&settings, &privacy, model, &context, |context| {
          transport.send(model, context, request, &carried)
        })
      };
      let options = ProviderRequestOptions {
        signal: carried.signal.clone(),
        stream_clock: carried.stream_clock.clone(),
        ..ProviderRequestOptions::default()
      };
      if let Some(catalog_model) =
        models.get_model(request_model.provider.as_str(), &request_model.id)
      {
        request_model.base_url = catalog_model.base_url;
      }
      if matches!(carried.account, RequestAccount::Stored(_)) {
        return models
          .issue_authenticated(&request_model, options, issue)
          .await;
      }
      let resolution = models
        .get_auth_for_model(
          &request_model,
          AuthResolutionOverrides {
            signal: carried.signal.clone(),
            ..AuthResolutionOverrides::default()
          },
        )
        .await?
        .ok_or_else(|| eukhe_ai::api::no_api_key_error(&request_model.provider))?;
      if let Some(base_url) = resolution.auth.base_url.filter(|url| !url.is_empty()) {
        request_model.base_url = base_url;
      }
      Ok(issue(
        &request_model,
        ProviderRequestOptions {
          api_key: resolution.auth.api_key,
          headers: resolution.auth.headers,
          env: resolution.env,
          ..options
        },
      ))
    })
  })
}

async fn finish_failure(
  inner: Arc<Inner>,
  out: WeakAssistantMessageEventStream,
  mut timing_clock: Option<RequestTiming>,
  mut message: AssistantMessage,
  backups: Option<String>,
  settings: &SettingsManager,
) {
  if let Some(clock) = timing_clock.as_mut() {
    clock.failed(&message);
  }
  if let Some((status, resume_at_ms)) = park_for_quota_reset(&inner, &message, settings).await {
    message.error_message = Some(status);
    let details = serde_json::json!({ "resumeAtMs": resume_at_ms });
    message
      .diagnostics
      .get_or_insert_with(Vec::new)
      .push(AssistantMessageDiagnostic {
        kind: DiagnosticKind::parse(QUOTA_PARK_DIAGNOSTIC),
        error: None,
        details: details.as_object().cloned(),
      });
  }
  if let Some(backups) = backups {
    message.error_message = Some(format!("{} {backups}", final_error_of(&message)));
  }
  finish_error(&out, ErrorReason::Error, message);
}

fn finish_error(
  out: &WeakAssistantMessageEventStream,
  reason: ErrorReason,
  error: AssistantMessage,
) {
  out.push(AssistantMessageEvent::Error { reason, error });
  out.end(None);
}

pub(crate) fn final_error_of(message: &AssistantMessage) -> &str {
  message
    .error_message
    .as_deref()
    .filter(|error| !error.is_empty())
    .unwrap_or("Unknown error")
}

fn failover_note(backups: &[(String, String)]) -> Option<String> {
  if backups.is_empty() {
    return None;
  }
  let tried: Vec<String> = backups
    .iter()
    .map(|(reference, error)| format!("failover to {reference} failed too: {error}"))
    .collect();
  Some(format!("({})", tried.join("; ")))
}

fn retry_limit(settings: &SettingsManager) -> u64 {
  if settings.get_retry_enabled() {
    settings.get_retry_max_retries()
  } else {
    0
  }
}

fn failover_policy(settings: &SettingsManager) -> ProviderFailoverPolicy {
  ProviderFailoverPolicy {
    enabled: settings.get_failover_enabled(),
    max_switches: u32::try_from(settings.get_failover_max_retries()).unwrap_or(u32::MAX),
    base_delay_ms: settings.get_failover_base_delay_ms(),
    max_delay_ms: settings.get_failover_max_delay_ms(),
  }
}

fn park_policy(settings: &SettingsManager) -> ProviderParkPolicy {
  ProviderParkPolicy {
    pause_until_reset: settings.get_park_pause_until_reset(),
    max_pause_ms: settings.get_park_max_pause_ms(),
    max_parks: u32::try_from(settings.get_park_max_parks())
      .unwrap_or(DEFAULT_PROVIDER_PARK_POLICY.max_parks),
  }
}

fn wait_cap_ms(settings: &SettingsManager) -> u64 {
  settings.get_max_retry_delay_ms()
}

fn context_has_images(context: &TranscriptContext) -> bool {
  context.messages().iter().any(|message| {
    if let Message::User(user) = message {
      user_content_has_images(&user.content)
    } else {
      false
    }
  })
}

fn user_content_has_images(content: &UserContent) -> bool {
  if let UserContent::Blocks(blocks) = content {
    blocks
      .iter()
      .any(|block| matches!(block, UserContentBlock::Image { .. }))
  } else {
    false
  }
}

fn terminal_message(
  model: &Model,
  stop_reason: StopReason,
  error_message: Option<String>,
) -> AssistantMessage {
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
    error_message,
    raw_stop_reason: None,
    end_turn: None,
    timestamp: now_millis(),
    duration_ms: None,
    timing: None,
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FallbackScope {
  Configured,
  Automatic,
}

impl FallbackScope {
  fn for_session(inner: &Inner, settings: &SettingsManager) -> Self {
    let chat = crate::providers::models::roles::role_model(
      settings.cvars(),
      eukhe_types::model_roles::ModelRole::Chat,
    );
    if inner
      .deps
      .explicit_model
      .load(std::sync::atomic::Ordering::Relaxed)
      || chat.selector.is_some()
    {
      Self::Configured
    } else {
      Self::Automatic
    }
  }

  fn candidates(self, settings: &SettingsManager, available: Vec<Model>) -> Vec<Model> {
    match self {
      Self::Configured => fallback::configured_models(settings, &available),
      Self::Automatic => available,
    }
  }
}

async fn failover_chain(
  inner: &Inner,
  primary: &Model,
  settings: &SettingsManager,
  carried: &CarriedOptions,
  scope: FallbackScope,
  images: bool,
) -> Vec<Model> {
  let available = credentialed_models(inner, carried, primary).await;
  let available = scope.candidates(settings, available);
  let parked = inner.parked_models.lock().unwrap_or_else(poisoned);
  std::iter::once(primary.clone())
    .chain(
      alternate_providers(primary, &available, |m| (m.provider.as_str(), &m.id))
        .into_iter()
        .filter(|candidate| {
          model_serves_images(images, candidate)
            && allowlist_allows(settings, candidate)
            && !parked.contains_key(&model_reference(candidate))
        }),
    )
    .collect()
}

async fn credentialed_models(
  inner: &Inner,
  carried: &CarriedOptions,
  serving: &Model,
) -> Vec<Model> {
  inner
    .models
    .get_available(
      None,
      AuthOperationOptions {
        signal: carried.signal.clone(),
      },
    )
    .await
    .unwrap_or_else(|error| {
      tracing::warn!(
          %error,
          "credential check failed; the request stays on {}",
          model_reference(serving)
      );
      Vec::new()
    })
}

enum AccountTurn {
  Go {
    delay_ms: u64,
    switch: Option<AccountSwitch>,
    cause: String,
    notify: bool,
  },
  Out(Why),
  Stays,
}

fn account_turn(
  inner: &Inner,
  settings: &SettingsManager,
  serving: &Model,
  route: &mut AccountRoute,
  message: &AssistantMessage,
  waits: u64,
) -> AccountTurn {
  let provider = serving.provider.as_str();
  let cap = wait_cap_ms(settings);
  let Some(failure) = AccountFailure::of(message, cap) else {
    return AccountTurn::Stays;
  };
  let (from, identity, to, delay_ms) =
    match inner
      .accounts
      .step(provider, route, failure, now_millis(), cap, waits)
    {
      None if !route.rejected.is_empty() && failure == AccountFailure::Login => {
        return AccountTurn::Out(Why::Failed {
          failures: 1,
          retries: 0,
        });
      }
      None => return AccountTurn::Stays,
      Some(AccountStep::Go {
        from,
        identity,
        to,
        delay_ms,
      }) => (from, identity, to, delay_ms),
      Some(AccountStep::Quota { until_ms }) => return AccountTurn::Out(Why::Quota { until_ms }),
      Some(AccountStep::Login) => return AccountTurn::Out(Why::Login),
    };
  let error = final_error_of(message);
  let cause = match failure {
    AccountFailure::Limit { until_ms } => format!(
      "the usage limit of {from} holds until {} ({error})",
      crate::storage::history::manager::format_iso(i64::try_from(until_ms).unwrap_or(i64::MAX))
    ),
    AccountFailure::Login => format!("{from} has no usable login ({error})"),
    AccountFailure::Unsupported => format!("{from} does not offer {}", serving.id),
  };
  inner.accounts.pin(provider, &identity);
  route.account = RequestAccount::Stored(identity);
  AccountTurn::Go {
    delay_ms,
    notify: failure != AccountFailure::Unsupported || delay_ms > 0,
    switch: (to != from).then(|| AccountSwitch {
      provider: provider.to_owned(),
      to,
      cause: cause.clone(),
    }),
    cause,
  }
}

fn record_switch(inner: &Inner, switch: AccountSwitch) {
  inner.switches.lock().unwrap_or_else(poisoned).push(switch);
}

async fn waited_out(carried: &CarriedOptions, delay_ms: u64) -> bool {
  if delay_ms == 0 {
    return false;
  }
  let sleep = tokio::time::sleep(Duration::from_millis(delay_ms));
  let Some(cancelled) = carried.signal.as_ref().map(AbortSignal::cancellation_token) else {
    sleep.await;
    return false;
  };
  tokio::select! {
      () = sleep => false,
      () = cancelled.cancelled() => true,
  }
}

struct MoveRequest<'a> {
  primary: &'a Model,
  primary_reference: &'a str,
  session_reference: &'a str,
  epoch: u64,
  scope: FallbackScope,
  moved: &'a [Model],
  failed_backups: &'a [(String, String)],
  images: bool,
  accounts_out: Option<Why>,
  transmission: Transmission,
}

impl MoveRequest<'_> {
  fn park(&self, inner: &Inner, model: &Model, reason: &str) {
    let mut parked = inner.parked_models.lock().unwrap_or_else(poisoned);
    if self.epoch == inner.routing_epoch.load(Ordering::Relaxed) {
      parked.insert(model_reference(model), reason.to_owned());
    }
  }

  fn failed_backup(&self, model: &Model) -> bool {
    let identity = (model.provider.as_str(), model.id.as_ref());
    self
      .failed_backups
      .iter()
      .any(|(failed, _)| failed.split_once('/') == Some(identity))
  }
}

enum Move {
  To {
    model: Box<Model>,
    reason: String,
    why: Why,
    sticky: bool,
  },
  Stays,
  Ends(Why),
}

fn lasting(inner: &Inner, model: &Model) -> bool {
  inner
    .models
    .get_provider(model.provider.as_str())
    .is_some_and(|provider| provider.dedups_requests)
}

fn admits(inner: &Inner, candidate: &Model, facts: Transmission) -> bool {
  eukhe_bend::expect_core(
    eukhe_bend::Entry::Transmission,
    transmission::admit(Transmission {
      candidate_lasting: lasting(inner, candidate),
      ..facts
    }),
  )
}

fn sticky_backup(inner: &Inner, requested: Model, facts: Transmission) -> (String, Model) {
  let reference = model_reference(&requested);
  let serving = inner.backup_serving.lock().unwrap_or_else(poisoned);
  let model = serving
    .get(&reference)
    .filter(|model| admits(inner, model, facts))
    .cloned()
    .unwrap_or(requested);
  (reference, model)
}

async fn show_switch_notice(inner: &Inner, text: &str) {
  let Some(root) = inner.deps.harness.root() else {
    return;
  };
  show_notice_row(
    &root,
    MODEL_BACKUP_SWITCH_CUSTOM_TYPE,
    text.to_owned(),
    &BACKGROUND_CONTEXT,
  )
  .await;
}

fn trigger_why(trigger: backups::Trigger) -> Why {
  match trigger {
    backups::Trigger::AuthRejected => Why::Login,
    backups::Trigger::UsageLimit | backups::Trigger::ModelGone => Why::Failed {
      failures: 1,
      retries: 0,
    },
  }
}

async fn backup_move(
  inner: &Inner,
  settings: &SettingsManager,
  carried: &CarriedOptions,
  request: &MoveRequest<'_>,
  failing: &Model,
  failure: &AssistantMessage,
) -> Option<Move> {
  let backups = settings.get_model_backups();
  if backups.is_empty() {
    return None;
  }
  let snapshot = inner.models.provider_models(None);
  let all = || super::catalog_models(&snapshot);
  let (references, diagnostics) = super::resolve_model_backup_references(
    backups,
    all,
    Some((failing.provider.as_str(), failing.id.as_ref())),
  );
  for diagnostic in diagnostics {
    tracing::warn!("{diagnostic}");
  }
  let trigger = backups::trigger(failure, request.accounts_out.as_ref())?;
  if references.is_empty() {
    return None;
  }
  let available = credentialed_models(inner, carried, failing).await;
  let credentialed = |model: &Model| {
    available
      .iter()
      .any(|known| known.provider == model.provider && known.id == model.id)
  };
  let now = now_millis();
  let entries: Vec<backups::Entry> = {
    let parked = inner.parked_models.lock().unwrap_or_else(poisoned);
    std::iter::once(failing)
      .chain(
        references
          .iter()
          .filter_map(|reference| super::model_by_reference(all(), reference)),
      )
      .map(|model| {
        let reference = model_reference(model);
        backups::Entry {
          tried: reference == request.primary_reference || request.failed_backup(model),
          dead: parked.contains_key(&reference),
          credentialed: credentialed(model),
          allowed: allowlist_allows(settings, model) && admits(inner, model, request.transmission),
          images: model_serves_images(request.images, model),
          exhausted: backups::quota_exhausted(
            QuotaBoard::latest(model.provider.as_str()).as_ref(),
            now,
          ),
          model,
        }
      })
      .collect()
  };
  let Some(model) = backups::pick(&entries) else {
    return Some(Move::Stays);
  };
  let reason = backups::switch_notice(model, trigger);
  request.park(inner, failing, &reason);
  record_move(inner, request.session_reference, model, trigger.text());
  show_switch_notice(inner, &reason).await;
  Some(Move::To {
    model: Box::new(model.clone()),
    reason,
    why: trigger_why(trigger),
    sticky: true,
  })
}

async fn model_move(
  inner: &Inner,
  settings: &SettingsManager,
  carried: &CarriedOptions,
  request: &MoveRequest<'_>,
  failing: &Model,
  failure: &AssistantMessage,
) -> Move {
  if let Some(backups_move) = backup_move(inner, settings, carried, request, failing, failure).await
  {
    return backups_move;
  }
  let Some(why) = request
    .accounts_out
    .or_else(|| failure_why(inner, settings, request, failure))
  else {
    return Move::Stays;
  };
  let available = credentialed_models(inner, carried, failing).await;
  let (candidates, defaults) = {
    let parked = inner.parked_models.lock().unwrap_or_else(poisoned);
    let serves = |model: &Model| {
      allowlist_allows(settings, model)
        && model_serves_images(request.images, model)
        && !request.failed_backup(model)
        && !parked.contains_key(&model_reference(model))
        && admits(inner, model, request.transmission)
    };
    let candidates: Vec<Model> = fallback::configured_models(settings, &available)
      .into_iter()
      .filter(|model| serves(model))
      .collect();
    let defaults = match request.scope {
      FallbackScope::Automatic => fallback::signed_in_defaults(&available),
      FallbackScope::Configured => Vec::new(),
    };
    let defaults: Vec<Model> = defaults
      .into_iter()
      .filter(|model| serves(model))
      .filter(|model| why != Why::Login || model.provider != failing.provider)
      .collect();
    (candidates, defaults)
  };
  let error = final_error_of(failure);
  match fallback::step(
    why,
    &candidates,
    &defaults,
    std::slice::from_ref(request.primary),
  ) {
    Step::Switch(at) => {
      let Some(model) = candidates.into_iter().chain(defaults).nth(at) else {
        return Move::Stays;
      };
      let reason = fallback::reason(why, failing, error);
      let sticky = backups::unsupported_model(failure);
      if sticky {
        request.park(inner, failing, &reason);
        show_switch_notice(
          inner,
          &backups::switch_notice(&model, backups::Trigger::ModelGone),
        )
        .await;
      }
      record_move(inner, request.primary_reference, &model, &reason);
      Move::To {
        model: Box::new(model),
        reason,
        why,
        sticky,
      }
    }
    Step::End(cause) => Move::Ends(cause),
    Step::Keep | Step::Hold { .. } => Move::Stays,
  }
}

fn failure_why(
  inner: &Inner,
  settings: &SettingsManager,
  request: &MoveRequest<'_>,
  failure: &AssistantMessage,
) -> Option<Why> {
  backups::login_rejected(failure)
    .then_some(Why::Login)
    .or_else(|| quota_reset_why(failure, settings))
    .or_else(|| failed_model_why(inner, settings, request, failure))
}

fn quota_reset_why(failure: &AssistantMessage, settings: &SettingsManager) -> Option<Why> {
  is_quota_block_failure(failure)
    .then(|| quota_failure_reset_ms(failure))
    .flatten()
    .filter(|reset_ms| *reset_ms > wait_cap_ms(settings))
    .map(|reset_ms| Why::Quota {
      until_ms: now_millis().saturating_add(reset_ms),
    })
}

fn failed_model_why(
  inner: &Inner,
  settings: &SettingsManager,
  request: &MoveRequest<'_>,
  failure: &AssistantMessage,
) -> Option<Why> {
  let unsupported = backups::unsupported_model(failure);
  let retryable = failure.stop_reason == StopReason::Error
    && !eukhe_ai::utils::retry::is_budget_refusal(failure)
    && (unsupported || is_retryable_assistant_error(failure));
  retryable.then(|| {
    if unsupported || !request.moved.is_empty() {
      Why::Failed {
        failures: 1,
        retries: 0,
      }
    } else {
      let mut counts = inner.failures.lock().unwrap_or_else(poisoned);
      let count = counts
        .entry(request.primary_reference.to_owned())
        .or_insert(0);
      *count = count.saturating_add(1);
      Why::Failed {
        failures: *count,
        retries: retry_limit(settings),
      }
    }
  })
}

fn record_move(inner: &Inner, from: &str, to: &Model, reason: &str) {
  let to = model_reference(to);
  let mut moves = inner.moves.lock().unwrap_or_else(poisoned);
  if let Some(recorded) = moves
    .iter_mut()
    .find(|recorded| recorded.from == from && recorded.to == to)
  {
    reason.clone_into(&mut recorded.reason);
  } else {
    moves.push(ModelMove {
      from: from.to_owned(),
      to,
      reason: reason.to_owned(),
    });
  }
}

fn allowlist_allows(settings: &SettingsManager, candidate: &Model) -> bool {
  super::enforce_allowlist(settings, &model_reference(candidate)).is_ok()
}

fn model_serves_images(images: bool, model: &Model) -> bool {
  !images || model.input.contains(&Modality::Image)
}

async fn restore_park(inner: &Arc<Inner>, conversation: ConversationId) {
  let Some(root) = inner.deps.harness.root() else {
    return;
  };
  let read = root
    .commit(
      move |tx| async move { read_park_doc(&tx, conversation).await },
      &BACKGROUND_CONTEXT,
    )
    .await;
  if let Some(state) = read.ok().flatten().filter(live_park) {
    *inner.park.lock().unwrap_or_else(poisoned) = Some(state);
  }
}

fn live_park(state: &ParkDocState) -> bool {
  state.park_count > 0 && state.resume_at_ms > 0
}

async fn read_park_doc(
  tx: &Tx,
  conversation: ConversationId,
) -> SessionResult<Option<ParkDocState>> {
  let draft = tx.doc(&PARK_DOC, conversation).await?;
  Ok(from_json(&draft.value()?).ok())
}

async fn write_park(
  inner: &Inner,
  state: Option<&ParkDocState>,
  custom_type: &'static str,
  data: serde_json::Value,
) -> SessionResult<()> {
  let Some(root) = inner.deps.harness.root() else {
    return Ok(());
  };
  let conversation = root.id();
  let state = state.cloned();
  root
    .commit(
      move |tx| async move {
        let draft = tx.doc(&PARK_DOC, conversation).await?;
        write_doc(&draft, &state.unwrap_or_default())?;
        tx.append_entry(
          conversation,
          CUSTOM_STATE_ENTRY.draft(&TypedEntryDraft {
            model: None,
            data: CustomStateData {
              custom_type: custom_type.to_owned(),
              data: Some(data),
            },
            head: None,
            edits: None,
          })?,
        )
        .await?;
        Ok(())
      },
      &BACKGROUND_CONTEXT,
    )
    .await
}

async fn park_for_quota_reset(
  inner: &Arc<Inner>,
  message: &AssistantMessage,
  settings: &SettingsManager,
) -> Option<(String, u64)> {
  if !is_quota_block_failure(message) {
    return None;
  }
  let reset_ms = quota_failure_reset_ms(message);
  let cap = wait_cap_ms(settings);
  if reset_ms.is_some_and(|reset| reset <= cap) {
    return None;
  }
  let error = final_error_of(message);
  let now = now_millis();
  let policy = park_policy(settings);
  let existing = inner.park.lock().unwrap_or_else(poisoned).clone();
  if let Some(park) = existing.as_ref().filter(|park| park.resume_at_ms > now) {
    let woken = park
      .job_id
      .as_deref()
      .is_some_and(|job_id| wake_job_active(inner, job_id));
    if !woken {
      let rebuilt = create_wake_job(inner, park.resume_at_ms).await?;
      let state = ParkDocState {
        job_id: Some(rebuilt.clone()),
        ..park.clone()
      };
      if let Err(write_error) = write_park(
        inner,
        Some(&state),
        PROVIDER_QUOTA_PARK_ENTRY,
        park_entry_data(park.resume_at_ms, park.park_count, Some(&rebuilt), None),
      )
      .await
      {
        tracing::warn!(error = %write_error, "quota park wake-rebuild write failed");
      }
      *inner.park.lock().unwrap_or_else(poisoned) = Some(state);
    }
    return Some((
      quota_already_parked_final_error(park.resume_at_ms, error),
      park.resume_at_ms,
    ));
  }
  let parks_used = existing.as_ref().map_or(0, |park| park.park_count);
  let time_left_ms = inner
    .deps
    .budget
    .report()
    .and_then(|report| report.deadline_ms)
    .map(|deadline| deadline.saturating_sub(now));
  let (resume_after_ms, end) =
    match provider_park_decision(parks_used, reset_ms, time_left_ms, &policy) {
      ProviderParkDecision::Park {
        resume_after_ms,
        end,
      } => (resume_after_ms, end),
      ProviderParkDecision::None {
        reason: NoParkReason::Disabled | NoParkReason::ParkBudget | NoParkReason::Deadline,
      } => {
        if let Some(park) = existing {
          cancel_park_wake(inner, Some(&park));
          clear_park(inner, "wake-error").await;
        }
        return None;
      }
      ProviderParkDecision::None {
        reason: NoParkReason::NoReset,
      } => return None,
    };
  let resume_at_ms = now.saturating_add(resume_after_ms);
  cancel_park_wake(inner, existing.as_ref());
  let job_id = create_wake_job(inner, resume_at_ms).await?;
  let park_count = parks_used + 1;
  let state = ParkDocState {
    resume_at_ms,
    park_count,
    job_id: Some(job_id.clone()),
    provider: Some(message.provider.as_str().to_owned()),
    wake_retries: 0,
  };
  if let Err(write_error) = write_park(
    inner,
    Some(&state),
    PROVIDER_QUOTA_PARK_ENTRY,
    park_entry_data(
      resume_at_ms,
      park_count,
      Some(&job_id),
      Some(message.provider.as_str()),
    ),
  )
  .await
  {
    tracing::warn!(error = %write_error, "quota park entry write failed, the park is declined");
    cancel_wake_job(inner, &job_id);
    return None;
  }
  *inner.park.lock().unwrap_or_else(poisoned) = Some(state);
  let wait = ParkedWait {
    reset_ms: reset_ms.unwrap_or_default(),
    retry_cap_ms: cap,
    park_ms: resume_after_ms,
    end,
    resume_at_ms,
    wake: park_wake(inner),
  };
  Some((quota_parked_final_error(&wait, error), resume_at_ms))
}

fn park_wake(inner: &Inner) -> ParkWake {
  let scheduler = inner
    .deps
    .cron
    .as_ref()
    .and_then(|cron| cron.mutation_hook.as_ref());
  match (scheduler, &inner.deps.storage_dir) {
    (Some(_), _) => ParkWake::Scheduled,
    (None, Some(_)) => ParkWake::Resume(inner.deps.session_id.clone()),
    (None, None) => ParkWake::Unsaved,
  }
}

async fn resume_if_parked(inner: &Arc<Inner>) {
  let Some(park) = inner.park.lock().unwrap_or_else(poisoned).clone() else {
    return;
  };
  let woken = park
    .job_id
    .as_deref()
    .is_some_and(|job_id| wake_job_fired(inner, job_id));
  if woken {
    clear_park(inner, "wake").await;
  } else {
    clear_park(inner, "early").await;
    submit_resume_marker(inner).await;
  }
}

async fn submit_resume_marker(inner: &Inner) {
  if let Some(root) = inner.deps.harness.root() {
    let submitted = root
      .submit(
        InputSubmissionDraft {
          origin: InputOrigin::QuotaResume,
          ..InputSubmissionDraft::new(QUOTA_RESUME_MARKER_TEXT.to_owned())
        },
        &BACKGROUND_CONTEXT,
      )
      .await;
    if let Err(error) = submitted {
      tracing::warn!(%error, "quota resume marker submission failed");
    }
  }
}

async fn clear_park(inner: &Arc<Inner>, outcome: &str) {
  let park = inner.park.lock().unwrap_or_else(poisoned).take();
  let Some(park) = park else {
    return;
  };
  cancel_park_wake(inner, Some(&park));
  if let Err(write_error) = write_park(
    inner,
    None,
    PROVIDER_QUOTA_RESUME_ENTRY,
    resume_entry_data(outcome),
  )
  .await
  {
    tracing::warn!(error = %write_error, "quota resume entry write failed (outcome {outcome})");
  }
}

async fn create_wake_job(inner: &Inner, resume_at_ms: u64) -> Option<String> {
  let store = cron_store(inner);
  let binding = inner
    .deps
    .cron
    .as_ref()
    .and_then(|cron| cron.binding.as_ref());
  let binding = if let Some(binding) = binding {
    SessionBinding {
      session_id: binding.session_id.clone(),
      session_file: binding.session_file.clone(),
      cwd: binding.cwd.clone(),
    }
  } else {
    SessionBinding {
      session_id: inner.deps.session_id.clone(),
      session_file: fallback_session_file(inner),
      cwd: inner.deps.cwd.display().to_string(),
    }
  };
  let schedule_text = format!(
    "at {}",
    crate::storage::history::manager::format_iso(i64::try_from(resume_at_ms).unwrap_or(i64::MAX))
  );
  let job = store
    .create(&CreateAgentCronJobInput {
      session_id: binding.session_id,
      session_file: binding.session_file,
      cwd: binding.cwd,
      source: Some(JobSource::QuotaResume),
      label: Some(QUOTA_RESUME_CRON_LABEL.to_owned()),
      prompt: QUOTA_RESUME_MARKER_TEXT.to_owned(),
      schedule_text,
      now: Some(now_millis()),
      ..Default::default()
    })
    .ok()?;
  if let Some(hook) = inner
    .deps
    .cron
    .as_ref()
    .and_then(|cron| cron.mutation_hook.clone())
  {
    hook(RlmHeartbeatMutation {
      job: job.clone(),
      drop_queued: false,
    })
    .await;
  }
  Some(job.id)
}

fn wake_job_in<T>(
  store: &AgentCronJobStore,
  job_id: &str,
  read: impl FnOnce(&AgentCronJob) -> T,
) -> Option<T> {
  store.list().iter().find(|job| job.id == job_id).map(read)
}

fn wake_job_active_in(store: &AgentCronJobStore, job_id: &str) -> bool {
  wake_job_in(store, job_id, |job| job.status == JobStatus::Active).unwrap_or(false)
}

fn wake_job_active(inner: &Inner, job_id: &str) -> bool {
  wake_job_active_in(&cron_store(inner), job_id)
}

fn wake_job_fired(inner: &Inner, job_id: &str) -> bool {
  wake_job_in(&cron_store(inner), job_id, |job| job.run_count > 0).unwrap_or(false)
}

fn cancel_wake_job(inner: &Inner, job_id: &str) {
  let store = cron_store(inner);
  if wake_job_active_in(&store, job_id) {
    if let Err(error) = store.cancel(job_id, now_millis()) {
      tracing::warn!(%error, "quota park wake-job cancel failed");
    }
  }
}

fn cancel_park_wake(inner: &Inner, park: Option<&ParkDocState>) {
  if let Some(job_id) = park.and_then(|park| park.job_id.as_deref()) {
    cancel_wake_job(inner, job_id);
  }
}

fn cron_store(inner: &Inner) -> Arc<AgentCronJobStore> {
  inner.deps.cron.as_ref().map_or_else(
    || {
      Arc::new(AgentCronJobStore::new(
        inner.deps.agent_dir.join("cron-jobs.json"),
      ))
    },
    |wiring| Arc::clone(&wiring.store),
  )
}

fn fallback_session_file(inner: &Inner) -> String {
  inner
    .deps
    .storage_dir
    .as_ref()
    .map_or_default(|dir| dir.display().to_string())
}

#[cfg(test)]
#[path = "provider_tests.rs"]
mod tests;
