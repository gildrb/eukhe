//! The worker's durable session host: one [`EukheSession`] (the durable
//! Harness with the eukhe extensions) per worker session, its storage
//! lease, and the event bridge that turns the shown conversation's durable
//! events into the daemon wire.
//!
//! The Harness owns persistence, the input inbox, retries, compaction, tool
//! execution, and crash resume. A worker that dies mid-run is relaunched by
//! the supervisor; its `create` reopens the same storage and `open_session`
//! resumes the run (no prompt replay, no queue snapshot).

pub(crate) mod bridge;
pub(crate) mod meta;
pub(crate) mod suspended;
pub mod translator;
pub mod wire_messages;

pub(crate) use bridge::{DurableView, EventBridge, ShownView};
pub use translator::{CoalesceMode, ConversationMirror, EventTranslator};

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eukhe_ai::models::Models;
use eukhe_ai::providers::faux_script::{
    create_faux_script_models, parse_faux_script_value, FauxScriptError,
};
use eukhe_ai::types::{Model, SimpleStreamOptions};
use eukhe_chord::context::Context;
use eukhe_core::durable::{
    compose_models_json, open_session, EukheSession, HostDeps, ModelRequest, OpenError,
    SessionConfig, SessionStorage,
};
use eukhe_durable::harness::{Conversation, Harness};
use eukhe_durable::session::{SessionError, SessionResult};

use crate::lease::SessionLease;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Why a session could not be hosted.
#[derive(Debug, thiserror::Error)]
pub(crate) enum HostError {
    #[error(transparent)]
    Lease(anyhow::Error),
    #[error(transparent)]
    Open(#[from] OpenError),
    #[error(transparent)]
    Session(#[from] SessionError),
}

/// A create-config faux script (`script`) as the model collection every
/// session of the worker shares: its responses are consumed in order across
/// the worker's sessions (a replacement continues the script where the
/// replaced session left it).
///
/// `"chatMemory": true` in the script (verification seam, default off)
/// gives the worker's root sessions the chat memory like an unscripted
/// session; the compactor's model calls (lines too long to be free) then
/// take the script's next responses, in order with the turns'.
#[derive(Clone)]
pub(crate) struct ScriptedModels {
    models: Models,
    model: ModelRequest,
    /// The scripted model the compactor asks, when the script opts into
    /// the chat memory.
    compactor: Option<Model>,
    /// The scripted provider, whose request counter tests observe.
    #[cfg(test)]
    provider: eukhe_ai::providers::faux_script::FauxScriptProvider,
}

impl ScriptedModels {
    /// # Errors
    ///
    /// The script is malformed.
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

    /// Model requests the script has served so far: the provider takes
    /// the script's next response when a request starts.
    #[cfg(test)]
    pub(crate) fn requests(&self) -> u64 {
        self.provider.call_count()
    }

    /// The compactor of a script that opts into the chat memory
    /// (`"chatMemory": true`), for the chat of session `session_id`;
    /// `None` keeps scripted sessions without it. Its collection is its
    /// own over the script's rows (their response queue stays shared), and
    /// every request it sends passes that session's budget.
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
            eukhe_core::durable::budget::wrap_models_with_budget(
                &models,
                &eukhe_core::durable::budget::BudgetGate::side(agent_dir, session_id),
            );
            ScriptedSummarizer { models, model }
        })
    }

    /// Whether the script serves instead of `request`: the script serves
    /// every turn of the session, whatever model the create named (the old
    /// scripted engine ignored the selection), so a missing request or one
    /// naming another provider (a scripted RLM child inheriting its
    /// parent's off-catalog selector) runs on the scripted model, since
    /// the script's collection holds no other provider to resolve it
    /// against.
    pub(crate) fn overrides(&self, request: Option<&ModelRequest>) -> bool {
        request.is_none_or(|request| {
            request
                .provider
                .as_deref()
                .is_some_and(|requested| Some(requested) != self.model.provider.as_deref())
        })
    }
}

/// The chat memory's compactor on a faux script: each call completes on
/// the scripted model (taking the script's next response).
pub(crate) struct ScriptedSummarizer {
    models: Models,
    model: Model,
}

impl eukhe_core::memory::Summarizer for ScriptedSummarizer {
    fn complete(
        &self,
        context: eukhe_types::pi_ai::Context,
        mut started: eukhe_core::memory::ResponseStarted,
    ) -> eukhe_core::memory::SummarizerFuture {
        let models = self.models.clone();
        let model = self.model.clone();
        Box::pin(async move {
            let message = models
                .complete_simple(&model, context, SimpleStreamOptions::default().into())
                .await;
            // A scripted reply arrives whole: its response starts with it.
            started.signal();
            Ok(message)
        })
    }
}

/// What the worker opens a session with.
pub(crate) struct HostRequest {
    /// The eukhe session config (cwd, id, storage, role, model, memory...).
    pub(crate) config: SessionConfig,
    /// The worker's faux script models: the session's models become them
    /// and its model the scripted one.
    pub(crate) scripted: Option<ScriptedModels>,
}

/// One open session on the worker.
pub(crate) struct HostedSession {
    session_id: String,
    storage_dir: Option<PathBuf>,
    harness: Harness,
    deps: Arc<HostDeps>,
    /// `None` once closed. Commands clone the `Arc` for the duration of
    /// one call; [`HostedSession::close`] closes it.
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
    /// Take the storage lease (JSONL storages), open the session (legacy
    /// import, Harness open, root, services, `resume()`), and return it.
    /// The event bridge starts separately ([`HostedSession::show`]).
    ///
    /// # Errors
    ///
    /// The lease is held by a live process, or the session cannot be
    /// opened.
    pub(crate) async fn open(
        request: HostRequest,
        agent_dir: &Path,
        cx: &Context,
    ) -> Result<Self, HostError> {
        let HostRequest {
            mut config,
            scripted,
        } = request;
        let storage_dir = match &config.storage {
            SessionStorage::Jsonl { dir, .. } => Some(dir.clone()),
            SessionStorage::Memory => None,
        };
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
            // The agent dir's `models.json` composes over the script (its
            // models list and switch like the old registry's).
            models_json_diagnostics = compose_models_json(&scripted.models, agent_dir);
            if scripted.overrides(config.model.as_ref()) {
                config.model = Some(scripted.model);
            }
            config.models = Some(scripted.models);
        }
        let session_id = config.session_id.clone();
        let session = open_session(config, cx).await?;
        // Each bad models.json entry shows on the settings-error row.
        session
            .deps()
            .settings
            .report(models_json_diagnostics.into_iter().map(|message| {
                eukhe_core::settings::SettingsError {
                    scope: eukhe_core::settings::SettingsScope::Global,
                    message,
                }
            }));
        Ok(Self {
            session_id,
            storage_dir,
            harness: session.harness().clone(),
            deps: Arc::clone(session.deps()),
            session: Mutex::new(Some(Arc::new(session))),
            lease: Mutex::new(lease),
            bridge: Mutex::new(None),
        })
    }

    /// The durable session id (`UUIDv7`).
    pub(crate) fn session_id(&self) -> &str {
        &self.session_id
    }

    /// `<sessions_dir>/<id>/`; `None` for an in-memory (`noSession`) session.
    pub(crate) fn storage_dir(&self) -> Option<&Path> {
        self.storage_dir.as_deref()
    }

    pub(crate) fn harness(&self) -> &Harness {
        &self.harness
    }

    pub(crate) fn deps(&self) -> &Arc<HostDeps> {
        &self.deps
    }

    /// The open session.
    ///
    /// # Errors
    ///
    /// `Harness is closed` after [`HostedSession::close`].
    pub(crate) fn session(&self) -> SessionResult<Arc<EukheSession>> {
        lock(&self.session)
            .clone()
            .ok_or_else(|| SessionError::error("Harness is closed"))
    }

    /// The conversation the user talks to (the session's main
    /// conversation: the root unless a fork or tree move changed it).
    ///
    /// # Errors
    ///
    /// `Harness is closed`.
    pub(crate) fn main(&self) -> SessionResult<Conversation> {
        Ok(self.session()?.main())
    }

    /// Resolves once every event batch committed so far reached the wire
    /// (immediately without a bridge).
    ///
    /// A commit publishes to its listeners in turn on the session line, so
    /// a submission waiter can wake before the event stream queued the same
    /// commit's frames. One read on the line first passes that publication.
    pub(crate) async fn events_delivered(&self) {
        if let Ok(main) = self.main() {
            // A closed harness ends the event stream too, which resolves
            // `delivered` below: the barrier read has nothing left to pass.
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

    /// Show `conversation`: stop the previous bridge, start one on it.
    ///
    /// # Errors
    ///
    /// The event stream cannot be attached.
    pub(crate) async fn show(
        &self,
        conversation: &Conversation,
        sink: bridge::BridgeSink,
    ) -> SessionResult<()> {
        let previous = lock(&self.bridge).take();
        if let Some(previous) = previous {
            previous.stop().await;
        }
        // The session's provider failover events ride along when this
        // session owns its model collection (faux-script shared ones have
        // no runtime).
        let provider_events = self
            .deps()
            .provider_runtime
            .get()
            .map(|runtime| runtime.subscribe());
        // The retry starts report the live policy (`retry.*`, pi-durable's
        // defaults when unset), resolved like the Harness resolves it and
        // re-read per start.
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
        )
        .await?;
        *lock(&self.bridge) = Some(started);
        Ok(())
    }

    /// Stop the bridge, close the Harness (pending commits flush), and
    /// release the storage lease. Idempotent.
    ///
    /// # Errors
    ///
    /// The Harness close fails (the lease is released either way).
    pub(crate) async fn close(&self, cx: &Context) -> SessionResult<()> {
        let bridge = lock(&self.bridge).take();
        if let Some(bridge) = bridge {
            bridge.stop().await;
        }
        let session = lock(&self.session).take();
        let closed = match session.map(Arc::try_unwrap) {
            Some(Ok(session)) => session.close(cx).await,
            // A command still holds the session for its call: close the
            // Harness under it (its extensions' services stop with the
            // last handle).
            Some(Err(shared)) => shared.harness().close(cx).await,
            None => Ok(()),
        };
        lock(&self.lease).take();
        closed
    }
}

/// The worker's session slot: the hosted session once `create` opened it.
/// Feature handlers clone the `Arc` out and never hold the slot's lock
/// across an await.
#[derive(Clone, Default)]
pub(crate) struct SessionSlot {
    inner: Arc<Mutex<Option<Arc<HostedSession>>>>,
}

impl SessionSlot {
    pub(crate) fn get(&self) -> Option<Arc<HostedSession>> {
        lock(&self.inner).clone()
    }

    /// Install `session`, returning the replaced one (the caller closes it).
    pub(crate) fn replace(&self, session: Arc<HostedSession>) -> Option<Arc<HostedSession>> {
        lock(&self.inner).replace(session)
    }

    pub(crate) fn take(&self) -> Option<Arc<HostedSession>> {
        lock(&self.inner).take()
    }
}

/// The storage of a session: `<sessions_dir>/<id>/`. A `sessionPath` names
/// either that directory or a legacy `<sessions_dir>/<id>.jsonl` (imported
/// on first open into the sibling directory).
#[must_use]
pub(crate) fn storage_for_path(path: &Path) -> (String, PathBuf) {
    if path
        .extension()
        .is_some_and(|extension| extension == "jsonl")
    {
        let id = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let dir = path.with_extension("");
        (id, dir)
    } else {
        let id = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        (id, path.to_path_buf())
    }
}

/// Whether a durable session exists at `path` (its directory, or a legacy
/// file still to import).
#[must_use]
pub(crate) fn session_exists(path: &Path) -> bool {
    let (_, dir) = storage_for_path(path);
    dir.is_dir() || path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_path_names_its_storage_dir() {
        let dir = Path::new("/s/0192a000-0000-7000-8000-0000000000f1");
        assert_eq!(
            storage_for_path(dir),
            (
                "0192a000-0000-7000-8000-0000000000f1".to_owned(),
                dir.to_path_buf()
            )
        );
        // A legacy JSONL file maps to the sibling directory it imports into.
        assert_eq!(
            storage_for_path(Path::new("/s/abc.jsonl")),
            ("abc".to_owned(), PathBuf::from("/s/abc"))
        );
    }

    #[test]
    fn a_session_exists_as_its_dir_or_a_legacy_file() {
        let root = tempfile::tempdir().expect("tempdir");
        let legacy = root.path().join("abc.jsonl");
        assert!(!session_exists(&legacy));
        std::fs::write(&legacy, "").expect("legacy file");
        assert!(session_exists(&legacy));
        let stored = root.path().join("def");
        assert!(!session_exists(&stored));
        std::fs::create_dir(&stored).expect("storage dir");
        assert!(session_exists(&stored));
        assert!(session_exists(&root.path().join("def.jsonl")));
    }
}
