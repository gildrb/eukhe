use std::borrow::{Borrow, Cow};
use std::collections::HashSet;
use std::sync::Arc;

use eukhe_ai::quirks::provider_default_model;
use eukhe_bend::rules::default_model::{
  resolve_default, DefaultMiss, DefaultResolution, SavedDefaultFacts,
};
use eukhe_bend::rules::glob::{self, GlobOptions};
use eukhe_bend::{expect_core, Entry};
use eukhe_types::ai::Model;
use eukhe_types::pi_ai::ModelThinkingLevel;

#[derive(Debug, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopedModel<'a> {
  pub model: &'a Model,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub thinking_level: Option<ModelThinkingLevel>,
}

fn is_alias(id: &str) -> bool {
  let Some([b'-', date @ ..]) = id.as_bytes().last_chunk::<9>() else {
    return true;
  };

  !std::str::from_utf8(date).is_ok_and(|date| date.parse::<u32>().is_ok())
}

const MODEL_ID_ALIASES: [(&str, &str, &str); 8] = [
  (CLOUDFLARE, "claude-fable-5.1", "claude-fable-5-1"),
  (CLOUDFLARE, "claude-haiku-4.5", "claude-haiku-4-5"),
  (CLOUDFLARE, "claude-opus-4.5", "claude-opus-4-5"),
  (CLOUDFLARE, "claude-opus-4.6", "claude-opus-4-6"),
  (CLOUDFLARE, "claude-opus-4.7", "claude-opus-4-7"),
  (CLOUDFLARE, "claude-opus-4.8", "claude-opus-4-8"),
  (CLOUDFLARE, "claude-sonnet-4.5", "claude-sonnet-4-5"),
  (CLOUDFLARE, "claude-sonnet-4.6", "claude-sonnet-4-6"),
];
const CLOUDFLARE: &str = "cloudflare-ai-gateway";

#[must_use]
pub fn model_id_alias(provider: &str, id: &str) -> Option<&'static str> {
  let id = id.trim();
  MODEL_ID_ALIASES
    .iter()
    .find(|(of, alias, _)| of.eq_ignore_ascii_case(provider) && alias.eq_ignore_ascii_case(id))
    .map(|(_, _, target)| *target)
}

fn aliased_model<'a>(
  provider: &str,
  id: &str,
  mut models: impl Iterator<Item = &'a Model>,
) -> Option<&'a Model> {
  let target = model_id_alias(provider, id)?;
  models.find(|model| model.provider.eq_ignore_ascii_case(provider) && model.id.as_ref() == target)
}

pub(crate) fn unique_or_else<T>(
  mut matches: impl Iterator<Item = T>,
  fallback: impl FnOnce() -> Option<T>,
) -> Option<T> {
  let Some(first) = matches.next() else {
    return fallback();
  };
  matches.next().is_none().then_some(first)
}

#[must_use]
pub fn find_exact_model_reference_match<'a, I>(reference: &str, models: I) -> Option<&'a Model>
where
  I: IntoIterator<Item = &'a Model>,
  I::IntoIter: Clone,
{
  exact_reference(reference, &models.into_iter(), model_key, aliased_model)
}

fn lowercase(value: &str) -> Cow<'_, str> {
  if value
    .bytes()
    .all(|byte| byte.is_ascii() && !byte.is_ascii_uppercase())
  {
    Cow::Borrowed(value)
  } else {
    Cow::Owned(value.to_lowercase())
  }
}

pub(crate) fn canonical_match((provider, id): (&str, &str), normalized: &str) -> bool {
  normalized
    .strip_prefix(lowercase(provider).as_ref())
    .and_then(|tail| tail.strip_prefix('/'))
    .is_some_and(|tail| lowercase(id) == tail)
}

pub(crate) fn suffix_match((provider, id): (&str, &str), suffix: &str) -> bool {
  let id = lowercase(id);
  id.ends_with(suffix)
    || suffix
      .strip_suffix(id.as_ref())
      .and_then(|prefix| prefix.strip_suffix('/'))
      .is_some_and(|prefix| lowercase(provider).ends_with(prefix))
}

pub(crate) fn exact_reference<'a, M: 'a, I: Iterator<Item = &'a M> + Clone>(
  reference: &str,
  available_models: &I,
  key: impl Fn(&M) -> (&str, &str),
  alias: impl FnOnce(&str, &str, I) -> Option<&'a M>,
) -> Option<&'a M> {
  let trimmed = reference.trim();
  if trimmed.is_empty() {
    return None;
  }
  let normalized = lowercase(trimmed);
  let bare = || {
    let matches = available_models
      .clone()
      .filter(|model| lowercase(key(model).1) == normalized);
    unique_or_else(matches, || None)
  };
  let Some((provider, id)) = trimmed.split_once('/') else {
    return bare();
  };
  let canonical = available_models
    .clone()
    .filter(|model| canonical_match(key(model), &normalized));
  unique_or_else(canonical, || {
    let parts = (provider.trim(), id.trim());
    let unchanged = parts == (provider, id);
    let (provider, id) = parts;
    if provider.is_empty() || id.is_empty() {
      return bare();
    }
    let alias_or_bare = || alias(provider, id, available_models.clone()).or_else(bare);
    if unchanged {
      return alias_or_bare();
    }
    let provider_key = lowercase(provider);
    let id_key = lowercase(id);
    let matches = available_models.clone().filter(|model| {
      let (candidate, name) = key(model);
      lowercase(candidate) == provider_key && lowercase(name) == id_key
    });
    unique_or_else(matches, alias_or_bare)
  })
}

fn fuzzy_match_model<'a>(
  pattern: &str,
  available_models: &'a [impl Borrow<Model>],
) -> Option<&'a Model> {
  let normalized = lowercase(pattern);
  available_models
    .iter()
    .map(Borrow::borrow)
    .filter(|model| {
      lowercase(&model.id).contains(normalized.as_ref())
        || lowercase(&model.name).contains(normalized.as_ref())
    })
    .max_by_key(|model| (is_alias(&model.id), &model.id))
}

#[must_use]
pub fn build_fallback_model(
  provider: &str,
  model_id: &str,
  available_models: &[Model],
) -> Option<Model> {
  let default_id = provider_default_model(provider)?;
  let mut model = preferred_or_first(
    available_models
      .iter()
      .filter(|model| model.provider == provider),
    [default_id],
  )?
  .clone();
  model.id = Arc::from(model_id);
  model.name = Arc::from(model_id);
  Some(model)
}

fn preferred_or_first<'a, 'id>(
  mut models: impl Iterator<Item = &'a Model> + Clone,
  ids: impl IntoIterator<Item = &'id str>,
) -> Option<&'a Model> {
  ids
    .into_iter()
    .find_map(|id| models.clone().find(|model| model.id.as_ref() == id))
    .or_else(|| models.next())
}

#[must_use]
pub fn find_preferred_default_model(available_models: &[impl Borrow<Model>]) -> Option<&Model> {
  available_models
    .iter()
    .map(Borrow::borrow)
    .find(|model| provider_default_model(&model.provider) == Some(model.id.as_ref()))
}

fn preferred_available(available: &[impl Borrow<Model>]) -> Option<&Model> {
  find_preferred_default_model(available).or_else(|| available.first().map(Borrow::borrow))
}

pub(crate) fn split_thinking_level(pattern: &str) -> (&str, Option<ModelThinkingLevel>) {
  pattern
    .rsplit_once(':')
    .and_then(|(prefix, suffix)| {
      ModelThinkingLevel::parse(suffix).map(|level| (prefix, Some(level)))
    })
    .unwrap_or((pattern, None))
}

struct ParsedModelResult<'a> {
  model: &'a Model,
  thinking_level: Option<ModelThinkingLevel>,
  warning: Option<String>,
}

fn parse_model_pattern<'a>(
  pattern: &str,
  available_models: &'a [impl Borrow<Model>],
  strict: bool,
  provider: Option<&str>,
) -> Option<ParsedModelResult<'a>> {
  let mut candidate = pattern;
  let mut thinking_level = None;
  let mut invalid = None;
  loop {
    if let Some(model) = fuzzy_exact(candidate, available_models, provider) {
      return Some(ParsedModelResult {
        model,
        thinking_level,
        warning: invalid.map(|(suffix, pattern)| {
          format!(
            "Invalid thinking level \"{suffix}\" in pattern \"{pattern}\". Using default instead."
          )
        }),
      });
    }
    let (prefix, suffix) = candidate.rsplit_once(':')?;
    let level = ModelThinkingLevel::parse(suffix);
    if candidate.len() == pattern.len() {
      thinking_level = level;
    }
    if level.is_none() {
      if strict {
        return None;
      }
      invalid.get_or_insert((suffix, candidate));
    }
    candidate = prefix;
  }
}

fn fuzzy_exact<'a>(
  pattern: &str,
  available_models: &'a [impl Borrow<Model>],
  provider: Option<&str>,
) -> Option<&'a Model> {
  let candidates = available_models
    .iter()
    .map(Borrow::borrow)
    .filter(|model| provider.is_none_or(|provider| model.provider == provider));
  if let Some(exact) = find_exact_model_reference_match(pattern, candidates.clone()) {
    return Some(exact);
  }
  if let Some(provider) = provider {
    return thinking_variant(provider, pattern, candidates.clone())
      .or_else(|| aliased_model(provider, pattern, candidates));
  }
  let names_a_provider = pattern.split_once('/').is_some_and(|(prefix, _)| {
    available_models
      .iter()
      .any(|model| model.borrow().provider.eq_ignore_ascii_case(prefix.trim()))
  });
  if names_a_provider {
    return None;
  }
  fuzzy_match_model(pattern, available_models)
}

fn thinking_variant<'a>(
  provider: &str,
  id: &str,
  mut models: impl Iterator<Item = &'a Model>,
) -> Option<&'a Model> {
  let logical = eukhe_tokens::thinking_variant_logical_id(provider, id.trim())?;
  models.find(|model| model.id.eq_ignore_ascii_case(&logical))
}

fn glob_groups(models: &[impl Borrow<Model>]) -> Vec<[Cow<'_, str>; 2]> {
  models
    .iter()
    .map(Borrow::borrow)
    .map(|model| {
      [
        Cow::Owned(model_reference(model)),
        Cow::Borrowed(model.id.as_ref()),
      ]
    })
    .collect()
}

#[must_use]
pub fn resolve_model_scope_from_models<'a>(
  patterns: &[String],
  available_models: &'a [impl Borrow<Model>],
) -> Vec<ScopedModel<'a>> {
  let matched = scope_matches(patterns, available_models);
  for warning in &matched.warnings {
    eprintln!("Warning: {warning}");
  }
  matched.models
}

#[derive(Debug, Default)]
pub struct ScopeMatches<'a> {
  pub models: Vec<ScopedModel<'a>>,
  pub warnings: Vec<String>,
}

#[must_use]
pub fn scope_matches<'a>(
  patterns: &[String],
  available_models: &'a [impl Borrow<Model>],
) -> ScopeMatches<'a> {
  let mut matched = ScopeMatches::default();
  let mut groups = None;
  let mut seen = HashSet::new();
  let mut include = |model: &'a Model, thinking_level| {
    if seen.insert(model_key(model)) {
      matched.models.push(ScopedModel {
        model,
        thinking_level,
      });
    }
  };
  for pattern in patterns {
    if pattern.contains(['*', '?', '[']) {
      let (glob_pattern, thinking_level) = split_thinking_level(pattern);
      let spellings = groups.get_or_insert_with(|| glob_groups(available_models));
      let variants = [lowercase(glob_pattern), Cow::Borrowed(glob_pattern)];
      let hits = expect_core(
        Entry::Glob,
        glob::match_groups(GlobOptions::default(), &variants, spellings),
      );
      let mut matching = available_models
        .iter()
        .zip(hits)
        .filter_map(|(model, hit)| hit.then_some(model.borrow()))
        .peekable();
      if matching.peek().is_some() {
        for model in matching {
          include(model, thinking_level);
        }
        continue;
      }
    } else if let Some(parsed) =
      parse_model_pattern(pattern, available_models, /*strict*/ false, None)
    {
      matched.warnings.extend(parsed.warning);
      include(parsed.model, parsed.thinking_level);
      continue;
    }
    matched
      .warnings
      .push(format!("No models match pattern \"{pattern}\""));
  }
  matched
}

pub(crate) fn model_reference(model: &Model) -> String {
  format!("{}/{}", model.provider, model.id)
}

pub(crate) fn model_key(model: &Model) -> (&str, &str) {
  (&model.provider, &model.id)
}

const EMPTY_CATALOG: &str =
  "No models available. Check your installation or add models to models.json.";

fn unknown_provider(provider: &str) -> String {
  format!(
    "Unknown provider \"{provider}\". Use \"eukhe model list\" to see available providers/models."
  )
}

fn model_not_found(display: &str) -> String {
  format!("Model \"{display}\" not found. Use \"eukhe model list\" to see available models.")
}

fn unscoped_cli_model<'a>(pattern: &str, models: &'a [Model]) -> Option<ParsedModelResult<'a>> {
  let lower = lowercase(pattern);
  models
    .iter()
    .find(|model| lowercase(&model.id) == lower || canonical_match(model_key(model), &lower))
    .map(|model| ParsedModelResult {
      model,
      thinking_level: None,
      warning: None,
    })
    .or_else(|| parse_model_pattern(pattern, models, /*strict*/ true, None))
}

/// # Errors
pub fn resolve_cli_model<'a>(
  cli_provider: Option<&str>,
  cli_model: &str,
  all_models: &'a [Model],
) -> Result<ScopedModel<'a>, String> {
  if all_models.is_empty() {
    return Err(EMPTY_CATALOG.to_owned());
  }
  let canonical = |name: &str| {
    let lower = name.to_lowercase();
    all_models
      .iter()
      .find(|model| lowercase(&model.provider) == lower)
      .map(|model| (model.provider.as_str(), lower))
  };
  let within = |(provider, pattern)| {
    parse_model_pattern(pattern, all_models, /*strict*/ true, Some(provider))
  };
  let (resolved, scoped) = if let Some(flag) = cli_provider {
    let Some((provider, key)) = canonical(flag) else {
      return Err(unknown_provider(flag));
    };
    let pattern = cli_model
      .match_indices('/')
      .nth(provider.matches('/').count())
      .filter(|(end, _)| cli_model[..*end].to_lowercase() == key)
      .map_or(cli_model, |(end, _)| &cli_model[end + 1..]);
    let scoped = (provider, pattern);
    let resolved = within((provider, cli_model)).or_else(|| within(scoped));
    (resolved, Some(scoped))
  } else {
    let scoped = cli_model
      .split_once('/')
      .and_then(|(name, pattern)| canonical(name).map(|(provider, _)| (provider, pattern)));
    let parsed = scoped
      .and_then(within)
      .or_else(|| unscoped_cli_model(cli_model, all_models));
    (parsed, scoped)
  };
  let Some(parsed) = resolved else {
    let display = scoped.map(|(provider, pattern)| format!("{provider}/{pattern}"));
    return Err(model_not_found(display.as_deref().unwrap_or(cli_model)));
  };
  Ok(ScopedModel {
    model: parsed.model,
    thinking_level: parsed.thinking_level,
  })
}

#[must_use]
pub fn failover_candidates(current: &Model, available: &[Model]) -> Vec<Model> {
  alternate_providers(current, available, model_key)
}

pub(crate) fn alternate_providers<M: Clone>(
  current: &M,
  available: &[M],
  key: impl Fn(&M) -> (&str, &str),
) -> Vec<M> {
  let (provider, id) = key(current);
  let mut candidates = Vec::new();
  for model in available {
    let (other, name) = key(model);
    if name == id && other != provider && !candidates.iter().any(|&m| key(m).0 == other) {
      candidates.push(model);
    }
  }
  let position = |p: &str| available.iter().position(|m| key(m).0 == p);
  if let Some(start) = position(provider) {
    candidates.sort_unstable_by_key(|m| {
      let at = position(key(m).0);
      (at <= Some(start), at)
    });
  }
  candidates.into_iter().cloned().collect()
}

#[derive(Clone, Copy)]
pub struct InitialModelOptions<'a> {
  pub cli_provider: Option<&'a str>,
  pub cli_model: Option<&'a str>,
  pub scoped_models: &'a [ScopedModel<'a>],
  pub is_continuing: bool,
  pub default_provider: Option<&'a str>,
  pub default_model_id: Option<&'a str>,
  pub all_models: &'a [Model],
  pub available_models: &'a [Model],
}

impl InitialModelOptions<'_> {
  fn active_scope(&self) -> Option<&[ScopedModel<'_>]> {
    (!self.is_continuing && !self.scoped_models.is_empty()).then_some(self.scoped_models)
  }

  fn saved_key(&self) -> Option<(&str, &str)> {
    self.default_provider.zip(self.default_model_id)
  }
}

#[must_use]
pub fn find_initial_model(options: &InitialModelOptions<'_>) -> Option<Model> {
  if let Some(provider) = options.cli_provider {
    if let Some(pattern) = options.cli_model {
      return resolve_cli_model(Some(provider), pattern, options.all_models)
        .ok()
        .map(|selected| selected.model.clone());
    }
    let saved_id = options
      .default_provider
      .filter(|saved| saved.eq_ignore_ascii_case(provider))
      .and(options.default_model_id);
    return [options.available_models, options.all_models]
      .into_iter()
      .find_map(|models| {
        let candidates = models
          .iter()
          .filter(|model| model.provider.eq_ignore_ascii_case(provider));
        let first = candidates.clone().next()?;
        let featured = provider_default_model(&first.provider);
        preferred_or_first(candidates, saved_id.into_iter().chain(featured)).cloned()
      });
  }
  let saved = options.saved_key();
  if let Some(scope) = options.active_scope() {
    let preferred = saved.and_then(|key| scope.iter().find(|entry| model_key(entry.model) == key));
    return preferred
      .or_else(|| scope.first())
      .map(|entry| entry.model.clone());
  }
  let available = options.available_models;
  saved
    .and_then(|key| {
      available
        .iter()
        .find(|model| model_key(model) == key)
        .cloned()
        .or_else(|| build_fallback_model(key.0, key.1, available))
    })
    .or_else(|| preferred_available(available).cloned())
}

fn checked_default<'a, 'catalog>(
  saved: Option<(&str, &str)>,
  mut all: impl Iterator<Item = &'catalog Model>,
  available: &'a [impl Borrow<Model>],
  scope: &[ScopedModel<'a>],
) -> Option<(SavedDefaultFacts, Option<ScopedModel<'a>>)> {
  let key = saved?;
  let credentialed = available
    .iter()
    .map(Borrow::borrow)
    .find(|model| model_key(model) == key);
  let scoped = scope
    .iter()
    .find(|row| model_key(row.model) == key)
    .copied();
  let facts = SavedDefaultFacts {
    in_catalog: all.any(|model| model_key(model) == key),
    has_credentials: credentialed.is_some(),
    out_of_scope: !scope.is_empty() && scoped.is_none(),
  };
  Some((facts, scoped.or_else(|| credentialed.map(unscoped))))
}

fn unscoped(model: &Model) -> ScopedModel<'_> {
  ScopedModel {
    model,
    thinking_level: None,
  }
}

#[must_use]
pub fn saved_default_facts(options: &InitialModelOptions<'_>) -> Option<SavedDefaultFacts> {
  checked_default(
    options.saved_key(),
    options.all_models.iter(),
    options.available_models,
    options.active_scope().unwrap_or_default(),
  )
  .map(|(facts, _)| facts)
}

pub(crate) struct DefaultSelection<'a> {
  pub selected: Option<ScopedModel<'a>>,
  pub miss: Option<DefaultMiss>,
}

pub(crate) fn default_selection<'a, 'catalog>(
  saved: Option<(&str, &str)>,
  all: impl Iterator<Item = &'catalog Model>,
  available: &'a [impl Borrow<Model>],
  scope: &[ScopedModel<'a>],
) -> DefaultSelection<'a> {
  let checked = checked_default(saved, all, available, scope);
  let facts = checked.map(|(facts, _)| facts);
  let has_next = !available.is_empty();
  let (selected, miss) = match resolve_default(facts, has_next) {
    DefaultResolution::Saved => (checked.and_then(|(_, row)| row), None),
    DefaultResolution::Next(miss) => (
      scope
        .first()
        .copied()
        .or_else(|| preferred_available(available).map(unscoped)),
      miss,
    ),
    DefaultResolution::Nothing => (None, None),
    DefaultResolution::Refused(miss) => (None, Some(miss)),
  };
  DefaultSelection { selected, miss }
}

#[must_use]
pub fn saved_default_miss(options: &InitialModelOptions<'_>) -> Option<DefaultMiss> {
  match resolve_default(saved_default_facts(options), true) {
    DefaultResolution::Next(miss) => miss,
    DefaultResolution::Refused(miss) => Some(miss),
    DefaultResolution::Saved | DefaultResolution::Nothing => None,
  }
}

pub(crate) fn unavailable_catalog_message(catalog_len: usize) -> String {
  if catalog_len == 0 {
    EMPTY_CATALOG.to_owned()
  } else {
    "No model has credentials. Run \"eukhe\" and use /login, set the provider's API key environment variable, or pass --model <provider>/<id> with --api-key.".to_owned()
  }
}

#[must_use]
pub fn initial_model_unavailable_message(options: &InitialModelOptions<'_>) -> String {
  match (options.cli_provider, options.cli_model) {
    (Some(provider), Some(pattern)) => {
      resolve_cli_model(Some(provider), pattern, options.all_models)
        .err()
        .unwrap_or_else(|| model_not_found(&format!("{provider}/{pattern}")))
    }
    (Some(provider), None) if !options.all_models.is_empty() => unknown_provider(provider),
    (None, _) | (Some(_), None) => unavailable_catalog_message(options.all_models.len()),
  }
}

#[cfg(test)]
#[path = "resolver_tests.rs"]
mod tests;
