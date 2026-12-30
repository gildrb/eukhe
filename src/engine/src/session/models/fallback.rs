use eukhe_ai::quirks::provider_defaults;
use eukhe_bend::rules::fallback::{self as rules, Choice, Why};
use eukhe_bend::{expect_core, Entry};
use eukhe_types::ai::Model as RegistryModel;
use eukhe_types::model_roles::ModelRole;
use eukhe_types::pi_ai::Model;

use super::failover::model_reference;
use crate::providers::models::resolver::{model_reference as registry_reference, scope_matches};
use crate::providers::models::roles::role_table;
use crate::resources::settings::SettingsManager;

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
      crate::storage::history::manager::format_iso(i64::try_from(until_ms).unwrap_or(i64::MAX))
    ),
    Why::Unset => "no model was chosen".to_owned(),
  }
}

#[cfg(test)]
#[path = "fallback_tests.rs"]
mod tests;
