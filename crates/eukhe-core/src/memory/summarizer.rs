use std::path::{Path, PathBuf};
use std::sync::Arc;

use eukhe_ai::api::simple_options::aux_output_cap;
use eukhe_ai::models::ModelsSimpleStreamOptions;
use eukhe_ai::types::{SimpleStreamOptions, StreamOptions};
use eukhe_chord::context::AbortController;
use eukhe_types::ai::ModelThinkingLevel;
use eukhe_types::daemon::AdmissionPriority;
use eukhe_types::model_roles::ModelRole;
use eukhe_types::pi_ai::{self, Context, ThinkingBudgets};
use futures::StreamExt;

use super::compactor::{ResponseStarted, Summarizer, SummarizerFuture};
use crate::admission::{local_admission, AdmissionHandle, AdmissionRequest, QueuedNotice};
use crate::durable::budget::{wrap_models_with_budget, BudgetGate};
use crate::models::roles::{role_model, role_table};

/// The `session_id` of every compactor request: providers key prompt-cache
/// routing on it, and the compactor's `<chat>` prefix is shared across
/// calls.
const COMPACTOR_SESSION: &str = "chat-memory-compactor";

/// The options of one compactor request: the cap of [`aux_output_cap`]
/// (the `high` budget of the user's `thinkingBudgets`, the providers'
/// default when it is not set, plus the answer's room, a line of
/// [`super::NODE`] bytes; the model's own output budget, often many times
/// larger, would let one call run on for minutes or hours), or the model's
/// own output budget when it is smaller (a model budget of 0 names none);
/// the `memory.thinking` effort; and the user's `thinkingBudgets`, which
/// the provider then fits into the cap.
fn request_options(
  model_max_tokens: u64,
  thinking: ModelThinkingLevel,
  thinking_budgets: Option<ThinkingBudgets>,
) -> SimpleStreamOptions {
  let cap = aux_output_cap(thinking_budgets.as_ref());
  let reasoning = thinking.reasoning();
  SimpleStreamOptions {
    stream: StreamOptions {
      session_id: Some(COMPACTOR_SESSION.to_string()),
      max_tokens: Some(match model_max_tokens {
        0 => cap,
        budget => budget.min(cap),
      }),
      ..StreamOptions::default()
    },
    reasoning,
    // `memory.thinking` off turns the call's reasoning off.
    disable_reasoning: reasoning.is_none(),
    thinking_budgets,
    ..SimpleStreamOptions::default()
  }
}

/// Cancels a compactor call's request when the call is dropped: the
/// provider streams on a task of its own, which only the signal stops.
struct AbortOnDrop(AbortController);

impl Drop for AbortOnDrop {
  fn drop(&mut self) {
    self.0.abort(None);
  }
}

/// The settings-backed compactor model.
#[derive(Clone)]
pub struct SettingsSummarizer {
  agent_dir: PathBuf,
  admission: AdmissionHandle,
  /// The budget every request passes: the daemon's account (the
  /// compactor of the shared chat, which works for no task) unless
  /// [`Self::for_session`] names the session it compacts for.
  budget: Arc<BudgetGate>,
}

impl SettingsSummarizer {
  /// Resolve against the settings, auth and models of `agent_dir`, and
  /// take every request's slot from `admission` (a daemon's supervisor
  /// registry). Its requests pass the daemon's budget account
  /// ([`BudgetGate::daemon`]) until [`Self::for_session`].
  #[must_use]
  pub fn new(agent_dir: PathBuf, admission: AdmissionHandle) -> SettingsSummarizer {
    SettingsSummarizer {
      budget: BudgetGate::daemon(&agent_dir),
      agent_dir,
      admission,
    }
  }

  /// This compactor working for the session `session_id` (the session
  /// whose chat it compacts): every request it sends passes that
  /// session's budget (a pass-through while the session has none), like
  /// the session's own requests.
  #[must_use]
  pub fn for_session(mut self, session_id: &str) -> SettingsSummarizer {
    self.budget = BudgetGate::side(&self.agent_dir, session_id);
    self
  }

  /// [`Self::new`] with this process's in-process authority, under the
  /// limits of `agent_dir`'s global settings as they are at each call:
  /// the compactor of a process without a daemon.
  #[must_use]
  pub fn in_process(agent_dir: PathBuf) -> SettingsSummarizer {
    let settings_dir = agent_dir.clone();
    let admission = local_admission(move || {
      crate::settings::SettingsManager::create(&settings_dir, &settings_dir).get_admission_limits()
    });
    SettingsSummarizer::new(agent_dir, admission)
  }
}

impl Summarizer for SettingsSummarizer {
  fn complete(&self, context: Context, mut started: ResponseStarted) -> SummarizerFuture {
    let agent_dir = self.agent_dir.clone();
    let admission = self.admission.clone();
    let budget = Arc::clone(&self.budget);
    Box::pin(async move {
      // Resolution reads settings and auth from disk and may refresh
      // an OAuth token with a blocking request: off the executor.
      let resolve_target = || {
        let agent_dir = agent_dir.clone();
        let budget = Arc::clone(&budget);
        async move {
          let target = tokio::task::spawn_blocking(move || resolve(&agent_dir))
            .await
            .map_err(|error| anyhow::anyhow!("compactor model resolution failed: {error}"))??;
          // The collection is this call's own: gate its rows.
          wrap_models_with_budget(&target.models, &budget);
          anyhow::Ok(target)
        }
      };
      let mut target = resolve_target().await?;
      loop {
        let (queued, mut waited) = tokio::sync::oneshot::channel();
        let permit = admission
          .acquire(AdmissionRequest {
            provider_id: target.model.provider.to_string(),
            priority: AdmissionPriority::Background,
            on_queued: QueuedNotice::new(move || {
              // The receiver lives until the acquire
              // returned, so the send cannot fail.
              let _ = queued.send(());
            }),
          })
          .await?;
        if waited.try_recv().is_ok() {
          let fresh = resolve_target().await?;
          let moved = fresh.model.provider != target.model.provider;
          target = fresh;
          if moved {
            continue;
          }
        }
        let abort = AbortOnDrop(AbortController::new());
        let mut options: ModelsSimpleStreamOptions = request_options(
          target.model.max_tokens,
          target.thinking,
          target.thinking_budgets.clone(),
        )
        .into();
        options.options.stream.request.signal = Some(abort.0.signal());
        options
          .options
          .stream
          .request
          .api_key
          .clone_from(&target.api_key);
        options.options.stream.request.headers = target.headers.as_ref().map(|headers| {
          headers
            .iter()
            .map(|(name, value)| (name.clone(), Some(value.clone())))
            .collect()
        });
        let stream = target
          .models
          .stream_simple(&target.model, context.clone(), options);
        let reply = async {
          // The response has started at its first event: the
          // calls waiting for this prefix may go now (§3.3).
          if stream.events().next().await.is_some() {
            started.signal();
          }
          stream.result().await
        };
        tokio::select! {
            biased;
            reply = reply => {
                return Ok(reply);
            }
            () = permit.preempted() => {}
        }
        // Preempted: the slot is gone already; the request stops
        // now, and the call asks for a slot again.
        drop(abort);
        tracing::debug!(
            target: "chat_memory",
            provider = %target.model.provider,
            "a session request preempted a compactor call; it resumes once the provider is free"
        );
      }
    })
  }
}

/// The compactor model as configured: the memory role's model
/// (`memory.model`, else `modelRoles.all`), else `auxiliaryModel`
/// (`provider/model-id`); `None` when it follows the default model. Reads
/// the global settings of `agent_dir`.
#[must_use]
pub fn configured_memory_model(agent_dir: &Path) -> Option<String> {
  let settings = crate::settings::SettingsManager::create(agent_dir, agent_dir);
  explicit_model(&settings)
}

fn explicit_model(settings: &crate::settings::SettingsManager) -> Option<String> {
  let rows = role_table(settings.cvars());
  let selector = |role: ModelRole| {
    rows
      .iter()
      .find(|row| row.role == role)
      .and_then(|row| row.selector.clone())
  };
  // The memory role's default is the auxiliary model's own setting
  // (with `modelRoles.all` set the memory role never defaults).
  selector(ModelRole::Memory).or_else(|| selector(ModelRole::Auxiliary))
}

struct Target {
  models: eukhe_ai::models::Models,
  model: pi_ai::Model,
  api_key: Option<String>,
  headers: Option<std::collections::BTreeMap<String, String>>,
  thinking: ModelThinkingLevel,
  thinking_budgets: Option<ThinkingBudgets>,
}

fn resolve(agent_dir: &Path) -> anyhow::Result<Target> {
  // The agent dir doubles as the cwd: the compactor serves every
  // project, so no project's settings may steer it.
  let settings = crate::settings::SettingsManager::create(agent_dir, agent_dir);
  let explicit = explicit_model(&settings);
  let auth = crate::auth::AuthStorage::create(agent_dir);
  let mut registry = crate::models::ModelRegistry::create(auth, agent_dir.join("models.json"));
  // A bad models.json entry drops its provider: a model the compactor
  // cannot find may be one of them, so its error names them.
  let models_json = match registry.diagnostics() {
    [] => String::new(),
    diagnostics => format!(" (models.json errors: {})", diagnostics.join("; ")),
  };
  let (selector, model) = if let Some(selector) = explicit {
    let Some(model) =
      crate::models::resolver::find_exact_model_reference_match(&selector, registry.get_all())
        .cloned()
    else {
      return Err(::core::convert::Into::into({
        anyhow::anyhow!(
          "the memory compactor model {selector} is not in the model catalog{models_json}"
        )
      }));
    };
    (selector, model)
  } else {
    let all = registry.get_all();
    let available = registry.get_available();
    let chat = role_model(settings.cvars(), ModelRole::Chat);
    let choice = crate::models::resolver::default_selection(
      chat.provider_model(),
      all.clone(),
      &available,
      &[],
    );
    if let Some(miss) = choice.miss {
      anyhow::bail!(
                "the saved default model {} did not run the memory compactor: {miss}{models_json}. Fix the default, or set memory.model (provider/model-id) in settings.json.",
                chat.selector.as_deref().unwrap_or_default()
            )
    }
    let Some(selected) = choice.selected else {
      return Err(::core::convert::Into::into({
        anyhow::anyhow!(
                "no model for the memory compactor: {} Or set memory.model (provider/model-id) in settings.json.",
                crate::models::resolver::unavailable_catalog_message(all.len())
            )
      }));
    };
    let selector = crate::models::resolver::model_reference(selected.model);
    (selector, selected.model.clone())
  };
  if let Some(allowlist) = settings.get_allowed_models() {
    if !crate::models::model_allowed(&selector, &allowlist) {
      anyhow::bail!(
                "the memory compactor model {selector} is outside allowedModels: set memory.model to an allowed model"
            );
    }
  }
  let resolved = registry.get_api_key_and_headers(&model);
  if !resolved.ok {
    anyhow::bail!(
      "no credentials for the memory compactor model {selector}: {}",
      resolved.error.as_deref().unwrap_or("run /login")
    );
  }
  let models = crate::durable::create_models(agent_dir).models;
  let Some(served) = models.get_model(&model.provider, &model.id) else {
    return Err(::core::convert::Into::into({
      anyhow::anyhow!(
        "the memory compactor model {selector} is not served by the model collection{models_json}"
      )
    }));
  };
  Ok(Target {
    models,
    model: served,
    api_key: resolved.api_key,
    headers: resolved.headers,
    thinking: settings.get_memory_thinking(),
    thinking_budgets: settings.get_thinking_budgets(),
  })
}

#[cfg(test)]
#[path = "summarizer_tests.rs"]
mod tests;
