//! Model resolution, scoping, and CLI selection. Port of model-resolver.ts.

use std::sync::Arc;

use eukhe_ai::quirks::provider_default_model;
use eukhe_bend::rules::glob::{self, GlobOptions};
use eukhe_bend::{expect_core, Entry};
use eukhe_types::ai::Model;
use eukhe_types::pi_ai::ModelThinkingLevel;

/// A resolved model plus an explicit thinking level from the pattern.
#[derive(Debug, Clone)]
pub struct ScopedModel {
    pub model: Model,
    pub thinking_level: Option<ModelThinkingLevel>,
}

/// True when a model id looks like an alias (no date suffix).
fn is_alias(id: &str) -> bool {
    if id.ends_with("-latest") {
        return true;
    }
    id.len() < 9
        || !id[id.len() - 9..].starts_with('-')
        || id[id.len() - 8..].parse::<u32>().is_err()
}

/// Model ids a provider's catalog once carried that now name another of
/// its models: `(provider, id, the model id it names)`. Cloudflare AI
/// Gateway's Claude route listed the dotted spellings of the Claude ids;
/// the gateway serves them under the dashed ids, which its catalog now
/// carries alone, so a dotted id a user typed or saved names the dashed
/// model.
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

/// The model id `provider`'s alias `id` names ([`MODEL_ID_ALIASES`]);
/// `None` when `id` is no alias of `provider`. Both compare without case.
#[must_use]
pub fn model_id_alias(provider: &str, id: &str) -> Option<&'static str> {
    let id = id.trim();
    MODEL_ID_ALIASES
        .iter()
        .find(|(of, alias, _)| of.eq_ignore_ascii_case(provider) && alias.eq_ignore_ascii_case(id))
        .map(|(_, _, target)| *target)
}

/// The model of `models` that `provider`'s alias `id` names.
fn aliased_model<'a>(
    provider: &str,
    id: &str,
    mut models: impl Iterator<Item = &'a Model>,
) -> Option<&'a Model> {
    let target = model_id_alias(provider, id)?;
    models
        .find(|model| model.provider.eq_ignore_ascii_case(provider) && model.id.as_ref() == target)
}

/// An ambiguous match stops the search. Only a miss tries the next spelling.
fn unique_or_else<'a>(
    mut matches: impl Iterator<Item = &'a Model>,
    fallback: impl FnOnce() -> Option<&'a Model>,
) -> Option<&'a Model> {
    let Some(first) = matches.next() else {
        return fallback();
    };
    (matches.count() == 0).then_some(first)
}

/// Exact reference match: canonical provider/id, provider/id split (an
/// alias of the provider included, [`MODEL_ID_ALIASES`]), or an
/// unambiguous bare id.
#[must_use]
pub fn find_exact_model_reference_match<'a, I>(reference: &str, models: I) -> Option<&'a Model>
where
    I: IntoIterator<Item = &'a Model>,
    I::IntoIter: Clone,
{
    let available_models = models.into_iter();
    let trimmed = reference.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = trimmed.to_lowercase();
    let canonical = available_models
        .clone()
        .filter(|model| model_reference(model).to_lowercase() == normalized);
    let bare = || {
        let matches = available_models
            .clone()
            .filter(|model| model.id.to_lowercase() == normalized);
        unique_or_else(matches, || None)
    };
    unique_or_else(canonical, || {
        let Some((provider, id)) = trimmed
            .split_once('/')
            .map(|(provider, id)| (provider.trim(), id.trim()))
            .filter(|(provider, id)| !provider.is_empty() && !id.is_empty())
        else {
            return bare();
        };
        let provider_key = provider.to_lowercase();
        let id_key = id.to_lowercase();
        let matches = available_models.clone().filter(|model| {
            model.provider.to_lowercase() == provider_key && model.id.to_lowercase() == id_key
        });
        unique_or_else(matches, || {
            aliased_model(provider, id, available_models.clone()).or_else(bare)
        })
    })
}

fn fuzzy_match_model<'a>(pattern: &str, available_models: &'a [Model]) -> Option<&'a Model> {
    let normalized = pattern.to_lowercase();
    available_models
        .iter()
        .filter(|model| {
            model.id.to_lowercase().contains(&normalized)
                || model.name.to_lowercase().contains(&normalized)
        })
        .max_by_key(|model| (is_alias(&model.id), &model.id))
}

/// Rebuild an unknown id on a provider template (custom/unlisted models).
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

/// Prefer the first available id in priority order, then catalog order.
fn preferred_or_first<'a, 'id>(
    mut models: impl Iterator<Item = &'a Model> + Clone,
    ids: impl IntoIterator<Item = &'id str>,
) -> Option<&'a Model> {
    ids.into_iter()
        .find_map(|id| models.clone().find(|model| model.id.as_ref() == id))
        .or_else(|| models.next())
}

/// Preferred default: the first available model that is its provider's
/// default (the quirks rulebook's `provider_defaults`).
#[must_use]
pub fn find_preferred_default_model(available_models: &[Model]) -> Option<&Model> {
    available_models
        .iter()
        .find(|model| provider_default_model(&model.provider) == Some(model.id.as_ref()))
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

/// `model:level` parsing; colon-suffixed ids (`OpenRouter` `:exacto`) fall
/// through when the suffix is not a valid level. `provider`: the provider
/// every candidate belongs to, whose retired thinking-variant ids and
/// aliases resolve to their model, and whose ids match only exactly
/// ([`fuzzy_exact`]).
fn parse_model_pattern<'a>(
    pattern: &str,
    available_models: &'a [Model],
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
                warning: invalid.map(|(suffix, pattern)| format!(
                    "Invalid thinking level \"{suffix}\" in pattern \"{pattern}\". Using default instead."
                )),
            });
        }
        let (prefix, suffix) = candidate.rsplit_once(':')?;
        let level = ModelThinkingLevel::parse(suffix);
        // The outermost suffix sets the level, the outermost invalid one
        // supplies a warning only if a shorter pattern resolves.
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

/// Exact match first, then a retired thinking variant of `provider`
/// (`X-thinking` names `X` when no model carries the id itself) or an
/// alias of `provider` ([`MODEL_ID_ALIASES`]), then fuzzy
/// (`tryMatchModel`). A selector that names a provider (`provider`, or a
/// `provider/` prefix naming a provider of `available_models`) resolves
/// exactly or not at all: a fuzzy match inside a provider runs another
/// model than the one named (`openrouter/anthropic/claude-opus-4` would
/// run `anthropic/claude-opus-4.8:batch`).
fn fuzzy_exact<'a>(
    pattern: &str,
    available_models: &'a [Model],
    provider: Option<&str>,
) -> Option<&'a Model> {
    let candidates = available_models
        .iter()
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
            .any(|model| model.provider.eq_ignore_ascii_case(prefix.trim()))
    });
    if names_a_provider {
        return None;
    }
    fuzzy_match_model(pattern, available_models)
}

/// The logical model of `provider` a thinking-variant id names.
fn thinking_variant<'a>(
    provider: &str,
    id: &str,
    mut models: impl Iterator<Item = &'a Model>,
) -> Option<&'a Model> {
    let logical = eukhe_tokens::thinking_variant_logical_id(provider, id.trim())?;
    models.find(|model| model.id.eq_ignore_ascii_case(&logical))
}

/// The models a glob (`?*[]` patterns, globset defaults) matches, as
/// written or lowercased, against provider/id or id; the compiled core
/// decides every model in one call.
fn glob_matching<'a>(pattern: &str, available_models: &'a [Model]) -> Vec<&'a Model> {
    let patterns = [pattern.to_lowercase(), pattern.to_string()];
    let groups: Vec<Vec<String>> = available_models
        .iter()
        .map(|model| vec![model_reference(model), model.id.to_string()])
        .collect();
    let hits = expect_core(
        Entry::Glob,
        glob::match_groups(GlobOptions::default(), &patterns, &groups),
    );
    available_models
        .iter()
        .zip(hits)
        .filter_map(|(model, hit)| hit.then_some(model))
        .collect()
}

/// Resolve model patterns to scoped models: exact/fuzzy for plain patterns,
/// glob expansion for wildcard patterns; `pattern:level` applies a level.
/// Each warning ([`scope_matches`]) goes to stderr.
#[must_use]
pub fn resolve_model_scope_from_models(
    patterns: &[String],
    available_models: &[Model],
) -> Vec<ScopedModel> {
    let matched = scope_matches(patterns, available_models);
    for warning in &matched.warnings {
        eprintln!("Warning: {warning}");
    }
    matched.models
}

/// The models a scope's patterns name, and what the user is warned of.
#[derive(Debug, Default)]
pub struct ScopeMatches {
    pub models: Vec<ScopedModel>,
    /// A pattern that matches no model, or names an invalid level.
    pub warnings: Vec<String>,
}

/// The scoped models of `patterns` among `available_models`, in pattern
/// order, each once, with the warnings of the patterns that miss.
#[must_use]
pub fn scope_matches(patterns: &[String], available_models: &[Model]) -> ScopeMatches {
    let mut matched = ScopeMatches::default();
    for pattern in patterns {
        if pattern.contains(['*', '?', '[']) {
            let (glob_pattern, thinking_level) = split_thinking_level(pattern);
            let matching = glob_matching(glob_pattern, available_models);
            if !matching.is_empty() {
                for model in matching {
                    push_scoped(&mut matched.models, model, thinking_level);
                }
                continue;
            }
        } else if let Some(parsed) =
            parse_model_pattern(pattern, available_models, /*strict*/ false, None)
        {
            matched.warnings.extend(parsed.warning);
            push_scoped(&mut matched.models, parsed.model, parsed.thinking_level);
            continue;
        }
        matched
            .warnings
            .push(format!("No models match pattern \"{pattern}\""));
    }
    matched
}

/// `model` at `thinking_level` joins `scoped` unless it is there.
fn push_scoped(
    scoped: &mut Vec<ScopedModel>,
    model: &Model,
    thinking_level: Option<ModelThinkingLevel>,
) {
    if !scoped
        .iter()
        .any(|sm| model_key(&sm.model) == model_key(model))
    {
        scoped.push(ScopedModel {
            model: model.clone(),
            thinking_level,
        });
    }
}

/// The `provider/id` selector spelling of a model.
pub(crate) fn model_reference(model: &Model) -> String {
    format!("{}/{}", model.provider, model.id)
}

pub(crate) fn model_key(model: &Model) -> (&str, &str) {
    (&model.provider, &model.id)
}

/// Result of CLI model resolution.
#[derive(Debug, Default)]
pub struct ResolveCliModelResult {
    pub model: Option<Model>,
    pub thinking_level: Option<ModelThinkingLevel>,
    pub warning: Option<String>,
    pub error: Option<String>,
}

const EMPTY_CATALOG: &str =
    "No models available. Check your installation or add models to models.json.";

fn unknown_provider(provider: &str) -> String {
    format!("Unknown provider \"{provider}\". Use \"eukhe model list\" to see available providers/models.")
}

fn model_not_found(display: &str) -> String {
    format!("Model \"{display}\" not found. Use \"eukhe model list\" to see available models.")
}

/// A slash can be part of a bare id, and a custom provider's id may hold
/// one too (`split_once('/')` then names no provider): try the selector
/// verbatim before parsing any level or shorthand.
fn unscoped_cli_model<'a>(pattern: &str, models: &'a [Model]) -> Option<ParsedModelResult<'a>> {
    let lower = pattern.to_lowercase();
    models
        .iter()
        .find(|model| {
            model.id.to_lowercase() == lower || model_reference(model).to_lowercase() == lower
        })
        .map(|model| ParsedModelResult {
            model,
            thinking_level: None,
            warning: None,
        })
        .or_else(|| parse_model_pattern(pattern, models, /*strict*/ true, None))
}

/// Resolve one model from `--provider`/`--model` flags against the full
/// catalog (not just auth-configured models). A selector that names a
/// provider (`--provider`, or a `provider/` prefix) resolves to that
/// provider's model of the id, its retired thinking variant or its alias
/// ([`MODEL_ID_ALIASES`]), else to "not found": never to another model
/// of the provider, nor to an id the catalog does not have.
#[must_use]
pub fn resolve_cli_model(
    cli_provider: Option<&str>,
    cli_model: &str,
    all_models: &[Model],
) -> ResolveCliModelResult {
    let failure = |error| ResolveCliModelResult {
        error: Some(error),
        ..ResolveCliModelResult::default()
    };
    if all_models.is_empty() {
        return failure(EMPTY_CATALOG.to_owned());
    }
    let canonical = |name: &str| {
        let lower = name.to_lowercase();
        all_models
            .iter()
            .find(|model| model.provider.to_lowercase() == lower)
            .map(|model| model.provider.as_str())
    };
    let scoped = if let Some(flag) = cli_provider {
        let Some(provider) = canonical(flag) else {
            return failure(unknown_provider(flag));
        };
        let prefix = format!("{provider}/");
        let pattern = if cli_model.to_lowercase().starts_with(&prefix.to_lowercase()) {
            &cli_model[prefix.len()..]
        } else {
            cli_model
        };
        Some((provider, pattern))
    } else {
        cli_model
            .split_once('/')
            .and_then(|(name, pattern)| canonical(name).map(|provider| (provider, pattern)))
    };
    let resolved = scoped
        .and_then(|(provider, pattern)| {
            parse_model_pattern(pattern, all_models, /*strict*/ true, Some(provider))
        })
        .or_else(|| {
            if cli_provider.is_some() {
                return None;
            }
            unscoped_cli_model(cli_model, all_models)
        });
    let Some(parsed) = resolved else {
        let display = scoped.map(|(provider, pattern)| format!("{provider}/{pattern}"));
        return failure(model_not_found(display.as_deref().unwrap_or(cli_model)));
    };
    ResolveCliModelResult {
        model: Some(parsed.model.clone()),
        thinking_level: parsed.thinking_level,
        warning: parsed.warning,
        error: None,
    }
}

/// Provider-failover candidates for `current`: the other providers serving
/// the same model id, in catalog order starting after `current`'s provider,
/// one per provider.
///
/// The list is what the provider-failover loop walks when the current
/// provider exhausts its retries; the caller passes the auth-configured
/// catalog (`ModelRegistry::get_available`) so unconfigured providers never
/// surprise the user with a switch. Rotation keeps the chain stable for
/// every starting provider: with catalog order A, B, C the candidates for
/// B are C then A.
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
    // Order by the provider's first appearance, not its first matching model.
    let position = |p: &str| available.iter().position(|m| key(m).0 == p);
    if let Some(start) = position(provider) {
        candidates.sort_unstable_by_key(|m| {
            let at = position(key(m).0);
            (at <= Some(start), at)
        });
    }
    candidates.into_iter().cloned().collect()
}

/// Inputs to the startup-model lookup (TS `findInitialModel`, composed with
/// the `--models`-scope handling from `prepareSessionOptions`).
#[derive(Clone, Copy)]
pub struct InitialModelOptions<'a> {
    /// Explicit `--provider` flag.
    pub cli_provider: Option<&'a str>,
    /// Explicit `--model` flag (a `provider/model` reference is inferred).
    pub cli_model: Option<&'a str>,
    /// Models resolved from `--models` patterns (against the available
    /// catalog, TS `resolveModelScope`).
    pub scoped_models: &'a [ScopedModel],
    /// A continued/resumed session skips the scoped-model step (TS
    /// `isContinuing`).
    pub is_continuing: bool,
    /// Saved default provider (settings `defaultProvider`).
    pub default_provider: Option<&'a str>,
    /// Saved default model id (settings `defaultModel`).
    pub default_model_id: Option<&'a str>,
    /// The full catalog (custom + built-in, auth not filtered).
    pub all_models: &'a [Model],
    /// The auth-configured catalog (TS `refreshAvailableModels`).
    pub available_models: &'a [Model],
}

impl InitialModelOptions<'_> {
    fn active_scope(&self) -> Option<&[ScopedModel]> {
        (!self.is_continuing && !self.scoped_models.is_empty()).then_some(self.scoped_models)
    }

    fn saved_key(&self) -> Option<(&str, &str)> {
        self.default_provider.zip(self.default_model_id)
    }
}

/// The startup model, in the TS priority order:
/// 1. CLI flags (`--provider` + `--model`, resolved against the full catalog;
///    an unresolved flagged model resolves to `None`, the caller's error)
/// 2. `--provider` alone: that provider's saved default, else its provider
///    default, else its first model — authenticated models first, then the
///    full catalog (an `--api-key` run); an unknown provider resolves to
///    `None`
/// 3. The `--models` scope: the saved default when it is in scope, else the
///    first scoped model (skipped for a continued session)
/// 4. The saved settings default, rebuilt from the provider template when the
///    saved id is missing from the catalog
/// 5. The first available model that is its provider's default
/// 6. The first available model.
///
/// `None` past step 2 means no model has credentials; it never falls back
/// to an unauthenticated catalog model.
/// [`initial_model_unavailable_message`] phrases the miss for the caller.
#[must_use]
pub fn find_initial_model(options: &InitialModelOptions<'_>) -> Option<Model> {
    if let Some(provider) = options.cli_provider {
        // A flagged model that cannot resolve fails the whole lookup; the
        // caller surfaces the error (TS exits the process at this point).
        if let Some(pattern) = options.cli_model {
            return resolve_cli_model(Some(provider), pattern, options.all_models).model;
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
        let preferred =
            saved.and_then(|key| scope.iter().find(|entry| model_key(&entry.model) == key));
        return preferred
            .or_else(|| scope.first())
            .map(|entry| entry.model.clone());
    }
    let available = options.available_models;
    saved
        .and_then(|key| {
            // A saved id missing from this build's snapshot survives on the
            // provider template.
            available
                .iter()
                .find(|model| model_key(model) == key)
                .cloned()
                .or_else(|| build_fallback_model(key.0, key.1, available))
        })
        .or_else(|| {
            find_preferred_default_model(available)
                .or_else(|| available.first())
                .cloned()
        })
}

/// Why the saved default model (settings `defaultProvider`/`defaultModel`)
/// cannot be the startup model. The startup chain never moves past the
/// saved default in silence: the caller reports the reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DefaultMiss {
    /// The model catalog has no model with this provider and id.
    NotInCatalog,
    /// The provider of the model has no credentials.
    NoCredentials,
    /// The set `enabledModels` scope does not include the model.
    NotInScope,
}

impl std::fmt::Display for DefaultMiss {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            DefaultMiss::NotInCatalog => "the model catalog does not have it",
            DefaultMiss::NoCredentials => "its provider has no credentials",
            DefaultMiss::NotInScope => "the enabledModels setting does not include it",
        })
    }
}

/// What the resolution knows of the saved default model
/// (`bend/default_model.bend` `In`): whether the full catalog has it,
/// whether the catalog with credentials has it, and whether a set
/// `--models` scope (the session is not continuing) leaves it out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavedDefaultFacts {
    pub in_catalog: bool,
    pub has_credentials: bool,
    pub out_of_scope: bool,
}

/// The facts of the saved default of `options`; `None` when nothing is
/// saved. The CLI flags of `options` are not read.
#[must_use]
pub fn saved_default_facts(options: &InitialModelOptions<'_>) -> Option<SavedDefaultFacts> {
    let key = options.saved_key()?;
    let is_saved = |model: &Model| model_key(model) == key;
    Some(SavedDefaultFacts {
        in_catalog: options.all_models.iter().any(is_saved),
        has_credentials: options.available_models.iter().any(is_saved),
        out_of_scope: options
            .active_scope()
            .is_some_and(|scope| !scope.iter().any(|scoped| is_saved(&scoped.model))),
    })
}

/// What the startup chain resolves with no model requested
/// (`bend/default_model.bend` `Res`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultResolution {
    /// The saved default runs.
    Saved,
    /// The chain's pick without the saved default runs; in place of the
    /// saved default (for this reason) when one is saved.
    Next(Option<DefaultMiss>),
    /// Nothing is saved and no model has credentials.
    Nothing,
    /// The saved default cannot run and no model runs in its place.
    Refused(DefaultMiss),
}

/// The resolution rule (`bend/default_model.bend` `resolve`, run by the
/// compiled core): the saved default's checks in order (the catalog, the
/// credentials, the scope), and whether the chain picks a model without
/// it (`has_next`). A saved default without credentials never gives way
/// to another provider.
///
/// # Panics
///
/// When the compiled core fails or answers out of shape: an inconsistent
/// build ([`eukhe_bend::expect_core`]).
#[must_use]
pub fn resolve_default(saved: Option<SavedDefaultFacts>, has_next: bool) -> DefaultResolution {
    use eukhe_bend::wire::{Reader, WireError, Writer};
    // The model ids are opaque to the rule: the saved default is 0 and
    // the chain's pick 1.
    let resolved = (|| -> Result<DefaultResolution, eukhe_bend::Error> {
        let mut request = Writer::new();
        let facts = saved.unwrap_or(SavedDefaultFacts {
            in_catalog: false,
            has_credentials: false,
            out_of_scope: false,
        });
        request
            .optional(saved.map(|_| 0), Writer::nat)
            .bool(facts.in_catalog)
            .bool(facts.has_credentials)
            .bool(facts.out_of_scope)
            .optional(has_next.then_some(1), Writer::nat);
        let reply = eukhe_bend::call(Entry::DefaultModel, &request.finish()?)?;
        let mut reader = Reader::reply(&reply)?;
        let out_of_shape = |expected| WireError::Malformed { at: 0, expected };
        let key = |reader: &mut Reader<'_>| -> Result<DefaultMiss, WireError> {
            reader.nat()?;
            match reader.tag_of(3, "a reason")? {
                0 => Ok(DefaultMiss::NotInCatalog),
                1 => Ok(DefaultMiss::NoCredentials),
                2 => Ok(DefaultMiss::NotInScope),
                _tag => Err(out_of_shape("a reason")),
            }
        };
        let resolution = match reader.tag_of(3, "a resolution")? {
            0 => {
                let saved_runs = reader.tag_of(2, "a pick")? == 0;
                if !saved_runs {
                    reader.nat()?;
                }
                let swapped = reader.tag_of(2, "a substitution")? == 1;
                match (saved_runs, swapped) {
                    (true, false) => DefaultResolution::Saved,
                    (true, true) => return Err(out_of_shape("a resolution").into()),
                    (false, false) => DefaultResolution::Next(None),
                    (false, true) => DefaultResolution::Next(Some(key(&mut reader)?)),
                }
            }
            1 => DefaultResolution::Nothing,
            2 => DefaultResolution::Refused(key(&mut reader)?),
            _tag => return Err(out_of_shape("a resolution").into()),
        };
        reader.end()?;
        Ok(resolution)
    })();
    eukhe_bend::expect_core(Entry::DefaultModel, resolved)
}

/// The first check the saved default of `options` fails, in this order:
/// the full catalog, the catalog with credentials, the `--models` scope
/// (when one is set and the session is not continuing). `None` when
/// nothing is saved or the saved default passes every check. The CLI
/// flags of `options` are not read: callers ask only when no flag picks
/// the model.
#[must_use]
pub fn saved_default_miss(options: &InitialModelOptions<'_>) -> Option<DefaultMiss> {
    match resolve_default(saved_default_facts(options), true) {
        DefaultResolution::Next(miss) => miss,
        DefaultResolution::Refused(miss) => Some(miss),
        DefaultResolution::Saved | DefaultResolution::Nothing => None,
    }
}

/// Why [`find_initial_model`] resolved nothing for `options`, naming the
/// fix: an empty catalog, the flagged model's resolution error, an unknown
/// `--provider`, or no model with credentials.
#[must_use]
pub fn initial_model_unavailable_message(options: &InitialModelOptions<'_>) -> String {
    if options.all_models.is_empty() {
        return EMPTY_CATALOG.to_owned();
    }
    match (options.cli_provider, options.cli_model) {
        (Some(provider), Some(pattern)) => {
            resolve_cli_model(Some(provider), pattern, options.all_models)
                .error
                .unwrap_or_else(|| model_not_found(&format!("{provider}/{pattern}")))
        }
        (Some(provider), None) => unknown_provider(provider),
        (None, Some(_) | None) => "No model has credentials. Run \"eukhe\" and use /login, set the provider's API key environment variable, or pass --model <provider>/<id> with --api-key.".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(provider: &str, id: &str, name: &str) -> Model {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": name, "api": "openai-completions", "provider": provider,
            "baseUrl": "", "reasoning": false, "input": [], "cost": {
                "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0
            },
            "contextWindow": 100_000, "maxTokens": 8192
        }))
        .unwrap()
    }

    fn catalog() -> Vec<Model> {
        vec![
            model("anthropic", "claude-sonnet-4-5", "Sonnet"),
            model("anthropic", "claude-sonnet-4-5-20250929", "Sonnet dated"),
            model("local-inference", "z-ai/glm-5.3", "GLM"),
            model("openrouter", "openai/gpt-4o", "GPT-4o"),
        ]
    }

    #[test]
    fn failover_candidates_order_by_catalog_after_current() {
        let mut catalog = catalog();
        catalog.push(model("zai", "z-ai/glm-5.3", "GLM via zai"));
        catalog.push(model("openrouter", "z-ai/glm-5.3", "GLM via openrouter"));
        catalog.push(model("zai", "z-ai/glm-5.3", "duplicate"));
        // Provider order comes from its first catalog appearance, even
        // when a different model introduced it. First matching entry wins.
        let candidates = |index: usize| failover_candidates(&catalog[index], &catalog);
        assert_eq!(candidates(2), [catalog[5].clone(), catalog[4].clone()]);
        assert_eq!(candidates(5), [catalog[4].clone(), catalog[2].clone()]);
        assert_eq!(candidates(4), [catalog[2].clone(), catalog[5].clone()]);
        let only = model("anthropic", "claude-sonnet-4-5", "Sonnet");
        assert_eq!(failover_candidates(&only, &catalog), Vec::<Model>::new());
    }

    #[test]
    fn exact_and_fuzzy_matching() {
        let catalog = catalog();
        let exact = find_exact_model_reference_match("anthropic/claude-sonnet-4-5", &catalog);
        assert_eq!(exact.map(|m| m.id.as_ref()), Some("claude-sonnet-4-5"));
        // Bare id matches uniquely.
        assert_eq!(
            fuzzy_exact("claude-sonnet", &catalog, None).map(|m| m.id.as_ref()),
            Some("claude-sonnet-4-5")
        );
        // Aliases beat dated versions in fuzzy matching.
        let fuzzy = fuzzy_match_model("claude-sonnet", &catalog);
        assert_eq!(fuzzy.map(|m| m.id.as_ref()), Some("claude-sonnet-4-5"));
    }

    #[test]
    fn scoped_patterns_and_thinking_levels() {
        let catalog = catalog();
        let patterns = vec!["claude-sonnet".to_string(), "z-ai/glm-5.3:high".to_string()];
        let scoped = resolve_model_scope_from_models(&patterns, &catalog);
        assert_eq!(scoped.len(), 2);
        assert_eq!(scoped[0].model.id.as_ref(), "claude-sonnet-4-5");
        assert!(scoped[0].thinking_level.is_none());
        assert_eq!(scoped[1].thinking_level, Some(ModelThinkingLevel::High));
    }

    #[test]
    fn cli_provider_model_resolution() {
        let catalog = catalog();
        let resolved = resolve_cli_model(Some("anthropic"), "claude-sonnet-4-5", &catalog);
        assert!(resolved.error.is_none());
        assert_eq!(
            resolved.model.as_ref().map(|m| m.id.as_ref()),
            Some("claude-sonnet-4-5")
        );

        let inferred = resolve_cli_model(None, "anthropic/claude-sonnet-4-5", &catalog);
        assert!(inferred.error.is_none());
        assert_eq!(
            inferred.model.as_ref().map(|m| m.provider.as_str()),
            Some("anthropic")
        );

        let unknown = resolve_cli_model(Some("nope"), "x", &catalog);
        assert!(unknown.error.unwrap().contains("Unknown provider"));

        // An id the provider does not carry is not found: no model runs
        // under an id the catalog does not have.
        let missing = resolve_cli_model(Some("anthropic"), "missing-model", &catalog);
        assert!(missing.model.is_none());
        assert_eq!(
            missing.error.as_deref(),
            Some(
                "Model \"anthropic/missing-model\" not found. Use \"eukhe model list\" to see available models."
            )
        );
    }

    /// A selector that names a provider (`--provider`, or a `provider/`
    /// prefix) resolves to the model of that id or to "not found": never
    /// to a model whose id or name contains it (`OpenRouter`'s
    /// `anthropic/claude-opus-4` is not `anthropic/claude-opus-4.8:batch`,
    /// `qwen/qwen3-235b-a22b` not its `-thinking-2507`, Codex's
    /// `gpt-5.3-codex` not `gpt-5.3-codex-spark`), with or without a level.
    #[test]
    fn a_selector_naming_a_provider_resolves_exactly_or_not_at_all() {
        let mut catalog = catalog();
        for (provider, id) in [
            ("openrouter", "anthropic/claude-opus-4.8:batch"),
            ("openrouter", "qwen/qwen3-235b-a22b-2507"),
            ("openrouter", "qwen/qwen3-235b-a22b-thinking-2507"),
            ("openai-codex", "gpt-5.3-codex-spark"),
            ("openai-codex", "gpt-5.4-codex"),
        ] {
            catalog.push(model(provider, id, id));
        }
        for (provider, selector, display) in [
            (
                Some("openrouter"),
                "anthropic/claude-opus-4",
                "openrouter/anthropic/claude-opus-4",
            ),
            (
                None,
                "openrouter/anthropic/claude-opus-4",
                "openrouter/anthropic/claude-opus-4",
            ),
            (
                Some("openrouter"),
                "anthropic/claude-opus-4:high",
                "openrouter/anthropic/claude-opus-4:high",
            ),
            (
                Some("openrouter"),
                "qwen/qwen3-235b-a22b",
                "openrouter/qwen/qwen3-235b-a22b",
            ),
            (
                None,
                "openrouter/qwen/qwen3-235b-a22b",
                "openrouter/qwen/qwen3-235b-a22b",
            ),
            (
                Some("openai-codex"),
                "gpt-5.3-codex",
                "openai-codex/gpt-5.3-codex",
            ),
            (
                None,
                "openai-codex/gpt-5.3-codex",
                "openai-codex/gpt-5.3-codex",
            ),
        ] {
            let resolved = resolve_cli_model(provider, selector, &catalog);
            assert_eq!(
                (resolved.model.map(|model| model.id.to_string()), resolved.error),
                (
                    None,
                    Some(format!(
                        "Model \"{display}\" not found. Use \"eukhe model list\" to see available models."
                    ))
                ),
                "{provider:?} {selector}"
            );
        }
        // The ids the catalog has still resolve, a level suffix included.
        let resolved = |provider: Option<&str>, selector: &str| {
            let result = resolve_cli_model(provider, selector, &catalog);
            (
                result.model.map(|model| model.id.to_string()),
                result.thinking_level,
            )
        };
        assert_eq!(
            resolved(Some("openrouter"), "anthropic/claude-opus-4.8:batch"),
            (Some("anthropic/claude-opus-4.8:batch".to_owned()), None)
        );
        assert_eq!(
            resolved(None, "openai-codex/gpt-5.3-codex-spark:high"),
            (
                Some("gpt-5.3-codex-spark".to_owned()),
                Some(ModelThinkingLevel::High)
            )
        );
        // A selector naming no provider keeps the shorthand match.
        assert_eq!(
            resolved(None, "claude-sonnet"),
            (Some("claude-sonnet-4-5".to_owned()), None)
        );
    }

    /// Cloudflare AI Gateway's 8 dotted Claude ids, which its catalog once
    /// listed, name its compiled dashed models: as `--provider` + `--model`,
    /// as a `provider/id` selector (with a level), and as a reference. The
    /// dotted id is no alias on another provider.
    #[test]
    fn cloudflare_dotted_claude_ids_name_the_dashed_models() {
        const DOTTED: [(&str, &str); 8] = [
            ("claude-fable-5.1", "claude-fable-5-1"),
            ("claude-haiku-4.5", "claude-haiku-4-5"),
            ("claude-opus-4.5", "claude-opus-4-5"),
            ("claude-opus-4.6", "claude-opus-4-6"),
            ("claude-opus-4.7", "claude-opus-4-7"),
            ("claude-opus-4.8", "claude-opus-4-8"),
            ("claude-sonnet-4.5", "claude-sonnet-4-5"),
            ("claude-sonnet-4.6", "claude-sonnet-4-6"),
        ];
        const PROVIDER: &str = "cloudflare-ai-gateway";
        assert_eq!(
            MODEL_ID_ALIASES.to_vec(),
            DOTTED
                .iter()
                .map(|(dotted, dashed)| (PROVIDER, *dotted, *dashed))
                .collect::<Vec<_>>()
        );
        let catalog = eukhe_models::transports::compiled_models();
        let named = |model: Option<&Model>| {
            model.map(|model| (model.provider.clone(), model.id.to_string()))
        };
        for (dotted, dashed) in DOTTED {
            let want = Some((PROVIDER.to_owned(), dashed.to_owned()));
            assert!(
                !catalog
                    .iter()
                    .any(|model| model.provider == PROVIDER && model.id.as_ref() == dotted),
                "{dotted} is no catalog id"
            );
            let flagged = resolve_cli_model(Some(PROVIDER), dotted, catalog);
            assert_eq!(named(flagged.model.as_ref()), want, "--model {dotted}");
            assert_eq!(flagged.thinking_level, None);
            let selector = resolve_cli_model(None, &format!("{PROVIDER}/{dotted}:high"), catalog);
            assert_eq!(
                named(selector.model.as_ref()),
                want,
                "{PROVIDER}/{dotted}:high"
            );
            assert_eq!(selector.thinking_level, Some(ModelThinkingLevel::High));
            let reference =
                find_exact_model_reference_match(&format!("{PROVIDER}/{dotted}"), catalog);
            assert_eq!(named(reference), want, "reference {dotted}");
            let elsewhere = resolve_cli_model(Some("anthropic"), dotted, catalog);
            assert!(elsewhere.model.is_none(), "anthropic/{dotted}");
        }
    }

    /// A provider's retired thinking-variant id (`X-thinking`) selects its
    /// logical model `X`, with or without a level suffix; a model that
    /// carries the id itself wins.
    #[test]
    fn thinking_variant_selectors_resolve_to_the_logical_model() {
        let mut catalog = catalog();
        catalog.push(model("vercel-ai-gateway", "alibaba/qwen3-max", "Qwen3 Max"));
        catalog.push(model(
            "vercel-ai-gateway",
            "alibaba/qwen3-max-preview",
            "Qwen3 Max Preview",
        ));
        let resolved = |pattern: &str, catalog: &[Model]| {
            let result = resolve_cli_model(Some("vercel-ai-gateway"), pattern, catalog);
            (
                result.model.map(|model| model.id.to_string()),
                result.thinking_level,
                result.warning,
            )
        };
        assert_eq!(
            resolved("alibaba/qwen3-max-thinking", &catalog),
            (Some("alibaba/qwen3-max".to_owned()), None, None)
        );
        assert_eq!(
            resolved("alibaba/qwen3-max-thinking:high", &catalog),
            (
                Some("alibaba/qwen3-max".to_owned()),
                Some(ModelThinkingLevel::High),
                None
            )
        );
        catalog.push(model(
            "vercel-ai-gateway",
            "alibaba/qwen3-max-thinking",
            "Qwen3 Max Thinking",
        ));
        assert_eq!(
            resolved("alibaba/qwen3-max-thinking", &catalog)
                .0
                .as_deref(),
            Some("alibaba/qwen3-max-thinking")
        );
    }

    #[test]
    fn openrouter_slash_ids_resolve_without_provider_inference() {
        let catalog = catalog();
        let resolved = resolve_cli_model(None, "openai/gpt-4o", &catalog);
        assert!(resolved.error.is_none());
        assert_eq!(
            resolved.model.as_ref().map(|m| m.provider.as_str()),
            Some("openrouter")
        );
    }

    #[test]
    fn initial_model_prefers_cli_flags() {
        let catalog = catalog();
        let options = InitialModelOptions {
            cli_provider: Some("anthropic"),
            cli_model: Some("claude-sonnet-4-5"),
            scoped_models: &[],
            is_continuing: false,
            default_provider: Some("openrouter"),
            default_model_id: Some("openai/gpt-4o"),
            all_models: &catalog,
            available_models: &catalog,
        };
        let model = find_initial_model(&options).expect("flagged model resolves");
        assert_eq!(model.provider, "anthropic");
        assert_eq!(model.id.as_ref(), "claude-sonnet-4-5");
    }

    #[test]
    fn initial_model_saved_default_wins_over_provider_default() {
        let catalog = catalog();
        let options = InitialModelOptions {
            cli_provider: None,
            cli_model: None,
            scoped_models: &[],
            is_continuing: false,
            default_provider: Some("anthropic"),
            default_model_id: Some("claude-sonnet-4-5"),
            all_models: &catalog,
            available_models: &catalog,
        };
        let model = find_initial_model(&options).expect("saved default resolves");
        assert_eq!(model.provider, "anthropic");
        assert_eq!(model.id.as_ref(), "claude-sonnet-4-5");
    }

    #[test]
    fn initial_model_rebuilds_missing_saved_id_on_template() {
        let catalog = catalog();
        let options = InitialModelOptions {
            cli_provider: None,
            cli_model: None,
            scoped_models: &[],
            is_continuing: false,
            default_provider: Some("anthropic"),
            default_model_id: Some("claude-future-model"),
            all_models: &catalog,
            available_models: &catalog,
        };
        let model = find_initial_model(&options).expect("template rebuild resolves");
        assert_eq!(model.provider, "anthropic");
        assert_eq!(model.id.as_ref(), "claude-future-model");
    }

    #[test]
    fn initial_model_falls_back_to_a_provider_default_then_first_available() {
        let mut catalog = catalog();
        catalog.push(model("zai", "glm-5.3", "GLM"));
        // The first available provider default (zai's glm-5.3) wins.
        let options = InitialModelOptions {
            cli_provider: None,
            cli_model: None,
            scoped_models: &[],
            is_continuing: false,
            default_provider: None,
            default_model_id: None,
            all_models: &catalog,
            available_models: &catalog,
        };
        let model = find_initial_model(&options).expect("provider default resolves");
        assert_eq!(
            (model.provider.as_str(), model.id.as_ref()),
            ("zai", "glm-5.3")
        );
        // Without one, the first available model takes over.
        let available: Vec<Model> = catalog
            .iter()
            .filter(|model| model.provider == "anthropic")
            .cloned()
            .collect();
        let fallback = InitialModelOptions {
            available_models: &available,
            ..options
        };
        let model = find_initial_model(&fallback).expect("first available resolves");
        assert_eq!(model.provider, "anthropic");
        assert_eq!(model.id.as_ref(), "claude-sonnet-4-5");
        // An empty available catalog resolves to nothing.
        let empty = InitialModelOptions {
            available_models: &[],
            ..options
        };
        assert_eq!(find_initial_model(&empty), None);
    }

    #[test]
    fn initial_model_scope_prefers_saved_default_in_scope() {
        let catalog = catalog();
        let scoped = resolve_model_scope_from_models(
            &["claude-sonnet".to_string(), "glm".to_string()],
            &catalog,
        );
        let options = InitialModelOptions {
            cli_provider: None,
            cli_model: None,
            scoped_models: &scoped,
            is_continuing: false,
            default_provider: Some("local-inference"),
            default_model_id: Some("z-ai/glm-5.3"),
            all_models: &catalog,
            available_models: &catalog,
        };
        let model = find_initial_model(&options).expect("scoped model resolves");
        assert_eq!(model.provider, "local-inference");
        // The saved default is in scope and wins over scoped order.
        assert_eq!(model.id.as_ref(), "z-ai/glm-5.3");
        // A continued session skips the scope entirely.
        let continued = InitialModelOptions {
            is_continuing: true,
            ..options
        };
        let model = find_initial_model(&continued).expect("saved default resolves");
        assert_eq!(model.provider, "local-inference");
        assert_eq!(model.id.as_ref(), "z-ai/glm-5.3");
    }
}
