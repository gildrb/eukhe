use std::path::PathBuf;

use anyhow::anyhow;
use serde_json::Value;

use crate::execution::kernel::shared::FACTIVITY_WATCH_TIMEOUT_MS_CAP;
use crate::orchestration::refinement::{HarnessState, RefinementKind};
use crate::providers::models::registry::ModelRegistry;
use crate::providers::models::resolver::{
  find_exact_model_reference_match, model_key, suffix_match, unique_or_else,
};
use eukhe_types::ai::Model as AiModel;

#[derive(Clone)]
pub struct FactoryHostConfig {
  pub agent_dir: PathBuf,
  pub global_harness_dir: PathBuf,
  pub local_harness_dir: Option<PathBuf>,
  pub session_model: Option<eukhe_types::pi_ai::Model>,
  pub allowed_models: Option<Vec<String>>,
}

#[derive(Clone)]
pub struct FactoryHost {
  config: FactoryHostConfig,
}

impl FactoryHost {
  #[must_use]
  pub fn new(config: FactoryHostConfig) -> Self {
    Self { config }
  }

  fn global_harness_state(&self) -> HarnessState {
    crate::orchestration::refinement::load_harness_state(
      &self.config.global_harness_dir,
      crate::orchestration::refinement::HarnessScope::Global,
    )
  }

  fn local_harness_state(&self) -> Option<HarnessState> {
    self.config.local_harness_dir.as_ref().map(|dir| {
      crate::orchestration::refinement::load_harness_state(
        dir,
        crate::orchestration::refinement::HarnessScope::Local,
      )
    })
  }

  fn spec_model_selectors(&self, spec_id: &str) -> Option<Vec<String>> {
    let (spec_scope, spec_id) = split_harness_scope(spec_id);
    let global = self.global_harness_state();
    let local = self.local_harness_state();
    let entry = spec_scope
      .stores(local.as_ref(), &global)
      .find_map(|store| {
        let entry = store.entries.get(&RefinementKind::Factory)?;
        entry.get(spec_id)
      })?;
    let arguments = entry
      .arguments
      .get("machine")
      .filter(|value| !value.is_null())
      .or_else(|| entry.arguments.get("dag").filter(|value| !value.is_null()))?;
    let Some(argument_object) = arguments.as_object() else {
      return Some(Vec::new());
    };
    let states = argument_object
      .get("states")
      .or_else(|| argument_object.get("nodes"))
      .and_then(Value::as_array)?;
    let mut selectors = Vec::new();
    for subagent in states.iter().filter_map(|state| state.get("subagent")) {
      let model = if let Some(inline) = subagent.as_object() {
        inline.get("model").and_then(Value::as_str)
      } else {
        let Some(reference) = subagent.as_str() else {
          continue;
        };
        let (reference_scope, reference) = split_harness_scope(reference);
        reference_scope
          .stores(local.as_ref(), &global)
          .find_map(|store| {
            let entries = store.entries.get(&RefinementKind::Subagent)?;
            entries
              .values()
              .find(|entry| entry.id == reference)
              .or_else(|| {
                entries
                  .values()
                  .filter(|entry| entry.title == reference)
                  .min_by_key(|entry| (&entry.path, &entry.id))
              })
          })
          .and_then(|entry| entry.metadata.get("model"))
          .and_then(Value::as_str)
      };
      let Some(model) = model.map(str::trim).filter(|model| !model.is_empty()) else {
        continue;
      };
      if !selectors.iter().any(|seen| seen == model) {
        selectors.push(model.to_owned());
      }
    }
    Some(selectors)
  }

  /// # Errors
  pub fn preflight_run(&self, spec_id: &str) -> anyhow::Result<()> {
    let Some(selectors) = self.spec_model_selectors(spec_id) else {
      return Ok(());
    };
    let mut registry = ModelRegistry::create(
      crate::providers::auth::AuthStorage::create(&self.config.agent_dir),
      self.config.agent_dir.join("models.json"),
    );
    let searchable = registry.get_rlm_searchable_models();
    let matches: Vec<Option<AiModel>> = selectors
      .iter()
      .map(|selector| resolve_declared_model(&searchable, selector).cloned())
      .collect();
    for (selector, model) in selectors.into_iter().zip(matches) {
      let Some(model) = model.or_else(|| self.session_model_fallback(&registry, &selector)) else {
        return Err(::core::convert::Into::into(unavailable_error(&selector)));
      };
      if let Some(allowlist) = &self.config.allowed_models {
        let pinned = format!("{}/{}", model.provider, model.id).to_lowercase();
        if !crate::providers::models::model_allowed(&pinned, allowlist) {
          anyhow::bail!("Requested factory model \"{pinned}\" is blocked by the model allowlist");
        }
      }
      let resolved = registry.get_api_key_and_headers(&model);
      if !resolved.ok {
        anyhow::bail!(
          "Model \"{}/{}\" is not authenticated: {}",
          model.provider,
          model.id,
          resolved.error.as_deref().unwrap_or("no credential found")
        );
      }
    }
    Ok(())
  }

  fn session_model_fallback(&self, registry: &ModelRegistry, selector: &str) -> Option<AiModel> {
    let session_model = self.config.session_model.as_ref()?;
    let provider = session_model.provider.as_str();
    let matches = selector
      .trim()
      .eq_ignore_ascii_case(&format!("{provider}/{}", session_model.id))
      || suffix_match(
        (provider, &session_model.id),
        &format!("/{}", selector.trim().to_lowercase()),
      );
    if !matches {
      return None;
    }
    (!registry.provider_auth_expired(provider)).then(|| session_model_to_ai_model(session_model))
  }
}

pub(super) fn session_model_to_ai_model(model: &eukhe_types::pi_ai::Model) -> AiModel {
  AiModel {
    id: model.id.clone(),
    name: model.name.clone(),
    api: model.api.clone(),
    provider: model.provider.as_str().to_owned(),
    base_url: model.base_url.clone(),
    reasoning: model.reasoning,
    thinking_level_map: None,
    input: Vec::new(),
    cost: eukhe_types::ai::ModelCost {
      input: model.cost.input.into(),
      output: model.cost.output.into(),
      cache_read: model.cost.cache_read.into(),
      cache_write: model.cost.cache_write.into(),
    },
    context_window: model.context_window,
    max_tokens: model.max_tokens,
    max_tokens_explicit: false,
    featured: None,
    headers: None,
    compat: None,
    int: None,
    tps: None,
  }
}

fn resolve_declared_model<'a>(searchable: &[&'a AiModel], selector: &str) -> Option<&'a AiModel> {
  let models = searchable.iter().copied();
  find_exact_model_reference_match(selector, models.clone()).or_else(|| {
    let suffix = format!("/{}", selector.trim().to_lowercase());
    let matches = models.filter(|model| suffix_match(model_key(model), &suffix));
    unique_or_else(matches, || None)
  })
}

fn unavailable_error(reference: &str) -> anyhow::Error {
  anyhow!(
        "Requested factory model \"{reference}\" is unavailable, unauthenticated, or expired; selectors use the form \"provider/model-id\" (e.g. \"anthropic/claude-sonnet-4-5\")"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
  Any,
  Local,
  Global,
}

impl Scope {
  fn stores<'a>(
    self,
    local: Option<&'a HarnessState>,
    global: &'a HarnessState,
  ) -> impl Iterator<Item = &'a HarnessState> {
    let (first, second) = match self {
      Self::Local => (local, None),
      Self::Global => (None, Some(global)),
      Self::Any => (local, Some(global)),
    };
    first.into_iter().chain(second)
  }
}

fn split_harness_scope(id: &str) -> (Scope, &str) {
  for (prefix, scope) in [("local:", Scope::Local), ("global:", Scope::Global)] {
    if let Some(rest) = id.strip_prefix(prefix).filter(|rest| !rest.is_empty()) {
      return (scope, rest);
    }
  }
  (Scope::Any, id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactoryActivityAction {
  Graph,
  Status,
  Watch,
  Run,
  Stop,
  Resume,
}

const ACTION_NAMES: [&str; 6] = ["graph", "status", "watch", "run", "stop", "resume"];

impl FactoryActivityAction {
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    ACTION_NAMES[self as usize]
  }

  fn parse(action: &str) -> Option<Self> {
    [
      Self::Graph,
      Self::Status,
      Self::Watch,
      Self::Run,
      Self::Stop,
      Self::Resume,
    ]
    .into_iter()
    .find(|candidate| candidate.as_str() == action)
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactoryActivityRequest {
  pub action: FactoryActivityAction,
  pub run_id: Option<String>,
  pub spec_id: Option<String>,
  pub timeout_ms: Option<u64>,
}

impl FactoryActivityRequest {
  /// # Errors
  pub fn parse(
    action: &str,
    run_id: Option<&str>,
    spec_id: Option<&str>,
    timeout_ms: Option<u64>,
  ) -> anyhow::Result<Self> {
    let Some(action) = FactoryActivityAction::parse(action) else {
      return Err(anyhow!("unknown factory activity action"));
    };
    let run_id = run_id.filter(|id| !id.trim().is_empty());
    let spec_id = spec_id.filter(|id| !id.trim().is_empty());
    match action {
      FactoryActivityAction::Graph => {}
      FactoryActivityAction::Run => {
        if spec_id.is_none() {
          return Err(anyhow!("factory activity run requires specId"));
        }
      }
      FactoryActivityAction::Status
      | FactoryActivityAction::Watch
      | FactoryActivityAction::Stop
      | FactoryActivityAction::Resume => {
        if run_id.is_none() {
          let action = action.as_str();
          return Err(anyhow!("factory activity {action} requires runId"));
        }
      }
    }
    if timeout_ms.is_some_and(|timeout| timeout > FACTIVITY_WATCH_TIMEOUT_MS_CAP) {
      return Err(anyhow!(
        "factory activity timeoutMs must be at most {FACTIVITY_WATCH_TIMEOUT_MS_CAP}"
      ));
    }
    Ok(Self {
      action,
      run_id: run_id.map(str::to_owned),
      spec_id: spec_id.map(str::to_owned),
      timeout_ms,
    })
  }
}

#[cfg(test)]
mod tests;
