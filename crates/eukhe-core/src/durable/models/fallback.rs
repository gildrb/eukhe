use eukhe_ai::quirks::provider_defaults;
use eukhe_bend::rules::fallback::{self as rules, Choice, Why};
use eukhe_bend::{expect_core, Entry};
use eukhe_types::ai::Model as RegistryModel;
use eukhe_types::model_roles::ModelRole;
use eukhe_types::pi_ai::Model;

use super::failover::model_reference;
use crate::models::resolver::{model_reference as registry_reference, scope_matches};
use crate::models::roles::role_table;
use crate::settings::SettingsManager;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
  Keep,
  Switch(usize),
  Hold { until_ms: u64 },
  End(Why),
}

#[must_use]
pub fn configured_models(settings: &SettingsManager, available: &[Model]) -> Vec<Model> {
  let registry: Vec<RegistryModel> = available
    .iter()
    .filter_map(|model| eukhe_models::pi_ai_model::registry_model(model).ok())
    .collect();
  configured_references(settings, &registry)
    .iter()
    .filter_map(|reference| super::model_by_reference(available, reference).cloned())
    .collect()
}

#[must_use]
pub fn configured_references(
  settings: &SettingsManager,
  available: &[RegistryModel],
) -> Vec<String> {
  let scoped = settings
    .get_enabled_models()
    .map_or_default(|patterns| scope_matches(&patterns, available).models)
    .into_iter()
    .map(|scoped| registry_reference(scoped.model));
  let roles = role_table(settings.cvars())
    .into_iter()
    .filter(|row| does_work(row.role))
    .filter_map(|row| {
      let (provider, id) = row.provider_model()?;
      available
        .iter()
        .find(|model| model.provider == provider && model.id.as_ref() == id)
        .map(registry_reference)
    });
  let mut references: Vec<String> = Vec::new();
  for candidate in scoped.chain(roles) {
    if !references.contains(&candidate) {
      references.push(candidate);
    }
  }
  references
}

const fn does_work(role: ModelRole) -> bool {
  match role {
    ModelRole::Chat
    | ModelRole::Image
    | ModelRole::Subagent
    | ModelRole::Worker
    | ModelRole::Gateway => true,
    ModelRole::Memory
    | ModelRole::Auxiliary
    | ModelRole::Query
    | ModelRole::Titles
    | ModelRole::Judge
    | ModelRole::Translate
    | ModelRole::Speech
    | ModelRole::Dictation => false,
  }
}

#[must_use]
pub fn signed_in_defaults(available: &[Model]) -> Vec<Model> {
  provider_defaults()
    .filter_map(|(provider, id)| super::model_by_id(available, provider, id).cloned())
    .collect()
}

#[must_use]
pub fn step(why: Why, candidates: &[Model], defaults: &[Model], tried: &[Model]) -> Step {
  let mut positions = std::collections::HashMap::new();
  let ids: Vec<u64> = candidates
    .iter()
    .chain(defaults)
    .chain(tried)
    .enumerate()
    .map(|(at, model)| {
      *positions
        .entry(model_reference(model))
        .or_insert_with(|| u64::try_from(at).unwrap_or(u64::MAX))
    })
    .collect();
  let (candidate_ids, rest) = ids.split_at(candidates.len());
  let (default_ids, tried_ids) = rest.split_at(defaults.len());
  match expect_core(
    Entry::Fallback,
    rules::choose(why, candidate_ids, default_ids, tried_ids),
  ) {
    Choice::Keep => Step::Keep,
    Choice::Switch(at) => usize::try_from(at)
      .ok()
      .filter(|at| *at < candidates.len() + defaults.len())
      .map_or(Step::End(why), Step::Switch),
    Choice::Hold { until_ms } => Step::Hold { until_ms },
    Choice::End(cause) => Step::End(cause),
  }
}

pub(crate) const LOGIN_FIX: &str = "Fix: run eukhe and type /login";

#[must_use]
pub fn end_report(cause: Why, from: &Model, error: &str) -> Option<String> {
  match cause {
    Why::Login => Some(format!(
      "The run ended: {}, and no other signed-in provider can take the run. {LOGIN_FIX} {}",
      reason(cause, from, error),
      from.provider
    )),
    Why::Failed { .. } | Why::Quota { .. } | Why::Unset => None,
  }
}

#[must_use]
pub fn reason(why: Why, from: &Model, error: &str) -> String {
  match why {
    Why::Failed { failures, .. } => format!(
      "{} failed {failures} time{} in a row ({error})",
      model_reference(from),
      if failures == 1 { "" } else { "s" }
    ),
    Why::Login => format!("{} has no usable login ({error})", from.provider),
    Why::Quota { until_ms } => format!(
      "the usage limit of {} holds until {} ({error})",
      from.provider,
      crate::session::manager::format_iso(i64::try_from(until_ms).unwrap_or(i64::MAX))
    ),
    Why::Unset => "no model was chosen".to_owned(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use eukhe_types::pi_ai::{Api, Modality, ModelCost, ProviderId};

  fn model(provider: &str, id: &str) -> Model {
    Model {
      id: id.into(),
      name: format!("{provider} {id}").into(),
      api: Api::parse("faux"),
      provider: ProviderId::parse(provider),
      base_url: String::new(),
      input: vec![Modality::Text],
      input_limits: None,
      cost: ModelCost::default(),
      headers: None,
      model_type: None,
      reasoning: false,
      thinking_level_map: None,
      prompt_cache: None,
      context_window: 100_000,
      max_tokens: 4_096,
      sampling_params: None,
      sampling_params_by_thinking_level: None,
      compat: None,
      featured: None,
    }
  }

  fn candidates(settings: &serde_json::Value, available: &[Model]) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("settings.json"), settings.to_string()).unwrap();
    let settings = SettingsManager::create(dir.path(), dir.path());
    configured_models(&settings, available)
      .iter()
      .map(model_reference)
      .collect()
  }

  #[test]
  fn candidates_are_the_work_models_with_credentials() {
    let available = [
      model("alpha", "a-1"),
      model("alpha", "a-2"),
      model("beta", "b-1"),
      model("beta", "b-2"),
      model("epsilon", "e-1"),
      model("zeta", "z-1"),
    ];
    assert_eq!(
      candidates(
        &serde_json::json!({
            "enabledModels": ["beta/b-1", "gamma/g-1"],
            "defaultProvider": "alpha",
            "defaultModel": "a-1",
            "imageModel": "epsilon/e-1",
            "subagentDefaultModel": "beta/b-2",
            "workerModel": "alpha/a-2",
            "gateway": { "signal": { "model": "zeta/z-1" } },
        }),
        &available
      ),
      [
        "beta/b-1",
        "alpha/a-1",
        "epsilon/e-1",
        "beta/b-2",
        "alpha/a-2",
        "zeta/z-1"
      ]
    );
  }

  #[test]
  fn a_side_jobs_model_is_a_candidate_only_when_it_also_does_work() {
    let available = [
      model("alpha", "a-1"),
      model("beta", "b-1"),
      model("delta", "d-1"),
      model("memory", "m-1"),
      model("query", "q-1"),
    ];
    assert_eq!(
      candidates(
        &serde_json::json!({
            "enabledModels": ["beta/b-1"],
            "defaultProvider": "alpha",
            "defaultModel": "a-1",
            "memory": { "model": "memory/m-1" },
            "auxiliaryModel": "delta/d-1",
            "rlm": { "queryModel": "query/q-1" },
        }),
        &available
      ),
      ["beta/b-1", "alpha/a-1"]
    );
    assert_eq!(
      candidates(
        &serde_json::json!({
            "enabledModels": ["beta/b-1"],
            "defaultProvider": "alpha",
            "defaultModel": "a-1",
            "memory": { "model": "beta/b-1" },
            "auxiliaryModel": "alpha/a-1",
        }),
        &available
      ),
      ["beta/b-1", "alpha/a-1"]
    );
  }

  #[test]
  fn defaults_are_the_signed_in_providers_default_models() {
    let default = |provider: &str| {
      model(
        provider,
        eukhe_ai::quirks::provider_default_model(provider).unwrap(),
      )
    };
    let available = [
      model("openai-codex", "not-the-default"),
      default("openai-codex"),
      default("anthropic"),
      model("faux", "f-1"),
    ];
    assert_eq!(
      signed_in_defaults(&available),
      [default("anthropic"), default("openai-codex")]
    );
  }

  #[test]
  fn the_step_names_the_first_untried_candidate_then_default() {
    let candidates = [model("p", "a"), model("q", "b"), model("r", "c")];
    let [a, b, c] = &candidates;
    let defaults = [b.clone(), model("s", "d")];
    assert_eq!(
      [
        step(Why::Login, &candidates, &[], &candidates[..1]),
        step(Why::Login, &candidates, &[], &candidates),
        step(Why::Login, &candidates, &defaults, &candidates),
        step(
          Why::Quota { until_ms: 7 },
          &candidates,
          &[],
          &[c.clone(), a.clone(), b.clone()]
        ),
        step(
          Why::Failed {
            failures: 1,
            retries: 3
          },
          &candidates,
          &defaults,
          &candidates[..1]
        ),
      ],
      [
        Step::Switch(1),
        Step::End(Why::Login),
        Step::Switch(4),
        Step::Hold { until_ms: 7 },
        Step::Keep
      ]
    );
  }

  #[test]
  fn an_end_on_a_login_names_the_login_command() {
    let from = model("anthropic", "claude-haiku-4-5");
    assert_eq!(
            [
                end_report(Why::Login, &from, "OAuth refresh failed for anthropic: 400"),
                end_report(
                    Why::Failed {
                        failures: 4,
                        retries: 3
                    },
                    &from,
                    "overloaded"
                ),
            ],
            [
                Some(
                    "The run ended: anthropic has no usable login (OAuth refresh failed for anthropic: 400), and no other signed-in provider can take the run. Fix: run eukhe and type /login anthropic"
                        .to_owned()
                ),
                None,
            ]
        );
  }
}
