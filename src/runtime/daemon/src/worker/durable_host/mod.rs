pub(crate) mod bridge;
pub(crate) mod meta;
pub(crate) mod suspended;
pub mod translator;
pub mod wire_messages;

pub(crate) use bridge::{DurableView, EventBridge, ShownView};
pub use translator::{CoalesceMode, ConversationMirror, EventTranslator};

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use eukhe_ai::models::Models;
use eukhe_ai::providers::faux_script::{
  create_faux_script_models, parse_faux_script_value, FauxScriptError,
};
use eukhe_ai::types::{Model, SimpleStreamOptions};
use eukhe_chord::context::Context;
use eukhe_core::session::{
  compose_models_json, open_session, EukheSession, HostDeps, ModelRequest, OpenError, SessionConfig,
};
use eukhe_core::storage::SessionLocation;
use eukhe_durable::harness::{Conversation, Harness};
use eukhe_durable::session::{SessionError, SessionResult};

use crate::job_notices::InFlight;
use crate::lease::SessionLease;
use crate::rlm_children::SupervisorChildSessions;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum HostError {
  #[error(transparent)]
  Lease(anyhow::Error),
  #[error(transparent)]
  Open(#[from] OpenError),
  #[error(transparent)]
  Session(#[from] SessionError),
}

#[derive(Clone)]
pub(crate) struct ScriptedModels {
  models: Models,
  model: ModelRequest,
  compactor: Option<Model>,
  #[cfg(test)]
  provider: eukhe_ai::providers::faux_script::FauxScriptProvider,
}

impl ScriptedModels {
  /// # Errors
  pub(crate) fn parse(script: &serde_json::Value) -> Result<Self, FauxScriptError> {
    let chat_memory = script
      .get("chatMemory")
      .and_then(serde_json::Value::as_bool);
    let parsed = parse_faux_script_value(script)?;
    let pattern = parsed.model.id.to_string();
    let (models, provider) = create_faux_script_models(parsed);
    let model = provider.get_model();
    Ok(Self {
      models,
      model: ModelRequest {
        provider: Some(model.provider.as_str().to_owned()),
        pattern,
      },
      compactor: (chat_memory == Some(true)).then_some(model),
      #[cfg(test)]
      provider,
    })
  }

  #[cfg(test)]
  pub(crate) fn requests(&self) -> u64 {
    self.provider.call_count()
  }

  pub(crate) fn chat_memory_summarizer(
    &self,
    agent_dir: &Path,
    session_id: &str,
  ) -> Option<ScriptedSummarizer> {
    self.compactor.clone().map(|model| {
      let models =
        eukhe_ai::models::create_models(eukhe_ai::models::CreateModelsOptions::default());
      for provider in self.models.get_providers() {
        models.set_provider((*provider).clone());
      }
      eukhe_core::budget::wrap_models_with_budget(
        &models,
        &eukhe_core::budget::BudgetGate::side(agent_dir, session_id),
      );
      ScriptedSummarizer { models, model }
    })
  }

  pub(crate) fn overrides(&self, request: Option<&ModelRequest>) -> bool {
    request.is_none_or(|request| {
      request
        .provider
        .as_deref()
        .is_some_and(|requested| Some(requested) != self.model.provider.as_deref())
    })
  }
}

pub(crate) struct ScriptedSummarizer {
  models: Models,
  model: Model,
}

impl eukhe_core::session::memory::Summarizer for ScriptedSummarizer {
  fn complete(
    &self,
    context: eukhe_types::pi_ai::Context,
    mut started: eukhe_core::session::memory::ResponseStarted,
  ) -> eukhe_core::session::memory::SummarizerFuture {
    let models = self.models.clone();
    let model = self.model.clone();
    Box::pin(async move {
      let message = models
        .complete_simple(&model, context, SimpleStreamOptions::default().into())
        .await;
      started.signal();
      Ok(message)
    })
  }
}

pub(crate) struct HostRequest {
  pub(crate) binding: Arc<SessionBinding>,
  pub(crate) config: SessionConfig,
  pub(crate) scripted: Option<ScriptedModels>,
  pub(crate) rlm_children: Option<Arc<SupervisorChildSessions>>,
  pub(crate) own_summary: Arc<Mutex<Option<serde_json::Value>>>,
}

pub(crate) struct HostedSession {
  pub(crate) binding: Arc<SessionBinding>,
  session_id: String,
  storage_dir: Option<PathBuf>,
  harness: Harness,
  deps: Arc<HostDeps>,
  rlm_children: Option<Arc<SupervisorChildSessions>>,
  own_summary: Arc<Mutex<Option<serde_json::Value>>>,
  session: Mutex<Option<Arc<EukheSession>>>,
  lease: Mutex<Option<Arc<SessionLease>>>,
  bridge: Mutex<Option<EventBridge>>,
}

impl std::fmt::Debug for HostedSession {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter
      .debug_struct("HostedSession")
      .field("session_id", &self.session_id)
      .field("storage_dir", &self.storage_dir)
      .finish_non_exhaustive()
  }
}

impl HostedSession {
  /// # Errors
  pub(crate) async fn open(
    request: HostRequest,
    agent_dir: &Path,
    cx: &Context,
  ) -> Result<Self, HostError> {
    let HostRequest {
      binding,
      mut config,
      scripted,
      rlm_children,
      own_summary,
    } = request;
    let storage_dir = config.storage.directory().map(std::borrow::Cow::into_owned);
    let lease = match &storage_dir {
      Some(dir) => {
        let (dir, agent_dir) = (dir.clone(), agent_dir.to_path_buf());
        let lease = tokio::task::spawn_blocking(move || {
          crate::lease::acquire_runtime_session_lease(&dir, &agent_dir)
        })
        .await
        .map_err(|error| HostError::Lease(error.into()))?
        .map_err(HostError::Lease)?;
        Some(Arc::new(lease))
      }
      None => None,
    };
    let mut models_json_diagnostics = Vec::new();
    if let Some(scripted) = scripted {
      models_json_diagnostics = compose_models_json(&scripted.models, agent_dir);
      if scripted.overrides(config.model.as_ref()) {
        config.model = Some(scripted.model);
      }
      config.models = Some(scripted.models);
    }
    let session_id = config.session_id.clone();
    if let Some(children) = &rlm_children {
      config.children = Some(children.clone());
    }
    let session = Arc::new(open_session(config, cx).await?);
    if let Some(children) = &rlm_children {
      children.bind_parent_session(&session);
    }
    session
      .deps()
      .settings
      .report(models_json_diagnostics.into_iter().map(|message| {
        eukhe_core::resources::settings::SettingsError {
          scope: eukhe_core::resources::settings::SettingsScope::Global,
          message,
        }
      }));
    Ok(Self {
      binding,
      session_id,
      storage_dir,
      harness: session.harness().clone(),
      deps: Arc::clone(session.deps()),
      rlm_children,
      own_summary,
      session: Mutex::new(Some(session)),
      lease: Mutex::new(lease),
      bridge: Mutex::new(None),
    })
  }

  pub(crate) fn session_id(&self) -> &str {
    &self.session_id
  }

  pub(crate) fn storage_dir(&self) -> Option<&Path> {
    self.storage_dir.as_deref()
  }

  pub(crate) fn harness(&self) -> &Harness {
    &self.harness
  }

  pub(crate) fn deps(&self) -> &Arc<HostDeps> {
    &self.deps
  }

  pub(crate) fn rlm_children(&self) -> Option<&SupervisorChildSessions> {
    self.rlm_children.as_deref()
  }

  pub(crate) fn publish_own_summary(&self, summary: &eukhe_types::daemon::SessionSummary) {
    *lock(&self.own_summary) = serde_json::to_value(summary).ok();
  }

  /// # Errors
  pub(crate) fn session(&self) -> SessionResult<Arc<EukheSession>> {
    lock(&self.session)
      .clone()
      .ok_or_else(|| SessionError::error("Harness is closed"))
  }

  /// # Errors
  pub(crate) fn main(&self) -> SessionResult<Conversation> {
    Ok(self.session()?.main())
  }

  pub(crate) async fn events_delivered(&self) {
    if let Ok(main) = self.main() {
      let barrier = self
        .harness
        .conversation(main.id(), &eukhe_chord::context::BACKGROUND_CONTEXT);
      if let Err(error) = barrier.await {
        eprintln!("eukhe-daemon worker: event delivery barrier read failed: {error}");
      }
    }
    let delivered = lock(&self.bridge).as_ref().map(EventBridge::delivered);
    if let Some(delivered) = delivered {
      delivered.await;
    }
  }

  /// # Errors
  pub(crate) async fn show(
    &self,
    conversation: &Conversation,
    sink: bridge::BridgeSink,
    publish: impl FnOnce(&mut super::SessionCore),
  ) -> SessionResult<()> {
    let previous = lock(&self.bridge).take();
    if let Some(previous) = previous {
      previous.stop(bridge::BridgeStop::Replace).await;
    }
    let provider_events = self
      .deps()
      .provider_runtime
      .get()
      .map(|runtime| runtime.subscribe());
    let settings = Arc::clone(&self.deps().settings);
    let retry_policy = translator::RetryPolicySource::new(move || {
      eukhe_durable::harness::agent::resolve_settings(Some(&settings.harness())).retry
    });
    let shape = bridge::ShapeWatch {
      pause: Arc::clone(&self.deps().run_pause),
      shape: self.deps().shape,
    };
    let started = EventBridge::start(
      &self.harness,
      conversation,
      provider_events,
      retry_policy,
      shape,
      sink,
      publish,
    )
    .await?;
    *lock(&self.bridge) = Some(started);
    Ok(())
  }

  /// # Errors
  pub(crate) async fn close(&self, cx: &Context) -> SessionResult<()> {
    let Some(session) = lock(&self.session).take() else {
      return Ok(());
    };
    let bridge = lock(&self.bridge).take();
    if let Some(bridge) = bridge {
      bridge.stop(bridge::BridgeStop::Close).await;
    }
    let closed = session.close(cx).await;
    lock(&self.lease).take();
    closed
  }
}

#[derive(Clone, Default)]
pub(crate) struct SessionSlot {
  inner: Arc<Mutex<Option<Arc<HostedSession>>>>,
}

#[derive(Default)]
pub(crate) struct SessionBinding {
  slot: Weak<Mutex<Option<Arc<HostedSession>>>>,
  pub(crate) wakes: Arc<InFlight>,
}

impl SessionBinding {
  pub(crate) fn current(self: &Arc<Self>) -> Option<Arc<HostedSession>> {
    let slot = self.slot.upgrade()?;
    let current = lock(&slot);
    current
      .as_ref()
      .filter(|hosted| Arc::ptr_eq(self, &hosted.binding))
      .cloned()
  }
}

impl SessionSlot {
  pub(crate) fn binding(&self) -> Arc<SessionBinding> {
    Arc::new(SessionBinding {
      slot: Arc::downgrade(&self.inner),
      wakes: Arc::default(),
    })
  }

  pub(crate) fn get(&self) -> Option<Arc<HostedSession>> {
    lock(&self.inner).clone()
  }

  pub(crate) fn replace(&self, session: Arc<HostedSession>) -> Option<Arc<HostedSession>> {
    lock(&self.inner).replace(session)
  }

  pub(crate) fn take(&self) -> Option<Arc<HostedSession>> {
    lock(&self.inner).take()
  }

  pub(crate) fn take_if(&self, expected: &Arc<HostedSession>) -> Option<Arc<HostedSession>> {
    let mut current = lock(&self.inner);
    if current
      .as_ref()
      .is_some_and(|current| Arc::ptr_eq(current, expected))
    {
      current.take()
    } else {
      None
    }
  }
}

#[must_use]
pub(crate) fn storage_for_path(path: &Path) -> (String, PathBuf) {
  let location = SessionLocation::from_path(path.to_owned());
  (location.session_id(), location.storage_dir())
}

/// # Errors
pub(crate) fn session_exists(path: &Path) -> std::io::Result<bool> {
  Ok(
    SessionLocation::from_path(path.to_owned())
      .saved()?
      .is_some(),
  )
}

#[cfg(test)]
#[path = "durable_host_tests.rs"]
mod tests;
