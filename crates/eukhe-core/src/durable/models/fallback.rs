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

/// What a request does after its model failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
  /// The run's own retry goes on with the model.
  Keep,
  /// The request goes on with the model at this place of the candidates,
  /// then the defaults.
  Switch(usize),
  /// The request waits for the usage limit's reset at `until_ms`.
  Hold { until_ms: u64 },
  /// The request ends with this failure: the cause its report names.
  End(Why),
}

/// The models the user configured, in the order a failed request tries
/// them ([`configured_references`]), as the runtime's models: each is one
/// of `available` (its provider has credentials), once.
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

/// The models the user configured to do the run's work ("provider/model-id"),
/// in the order a failed request tries them: the `enabledModels` scope, then
/// the model of each work role ([`does_work`]), in `ModelRole::ALL` order
/// (the chat role's is `defaultProvider`/`defaultModel`). A model configured
/// only for a side job (memory, summaries, titles, judgments, translation,
/// `rlm.query`) is none. Each is one of `available` (its provider has
/// credentials), once.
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

/// Whether `role`'s model does the run's work (the chat, the worker,
/// subagents, turns with images, the phone gateway), so a failed run may
/// go on with it. A side job's model (memory, summaries, `rlm.query`,
/// titles, judgments, translation, speech, dictation) never takes the run.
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

/// The default model of each provider the user is signed in to, in
/// provider id order: each is one of `available` (its provider has
/// credentials) and the provider's default
/// ([`eukhe_ai::quirks::provider_defaults`]).
#[must_use]
pub fn signed_in_defaults(available: &[Model]) -> Vec<Model> {
  provider_defaults()
    .filter_map(|(provider, id)| super::model_by_id(available, provider, id).cloned())
    .collect()
}

/// What a request does after its model failed for `why`, with the
/// configured `candidates` in order, the signed-in `defaults` in order,
/// and the models it already `tried` (its own model first)
/// (`rules::choose`). Each model is named by its first place in
/// `candidates`, then `defaults`, then `tried`; a switch names its place
/// in `candidates` then `defaults`.
#[must_use]
pub fn step(why: Why, candidates: &[Model], defaults: &[Model], tried: &[Model]) -> Step {
  // A reference always denotes its first position across all three lists.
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

/// The fix an end report on a provider without a usable login names,
/// before the provider's id.
pub(crate) const LOGIN_FIX: &str = "Fix: run eukhe and type /login";

/// The report of a request that ended because `from` failed for `cause`
/// ([`Step::End`]) and no other model could take it: the cause and the
/// one command that fixes it. `None` for a cause with no such command
/// (the provider's own failure stands).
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

/// Why a request left `from`, for the run's report: the failure, with the
/// provider's own error.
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
#[path = "fallback_tests.rs"]
mod tests;
