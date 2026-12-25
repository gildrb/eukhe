use std::collections::BinaryHeap;

use serde_json::Value;

use crate::models::resolver::{
  canonical_match, model_key, model_reference, suffix_match, unique_or_else,
};

/// Thinking levels the RLM surface accepts, matching the TS `THINKING_LEVELS`
/// (`core/thinking-levels.ts`); the values live in `eukhe-types`.
pub const THINKING_LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

const RLM_SUBAGENT_SESSION_NAME_MAX_LENGTH: usize = 64;
pub const DEFAULT_RLM_MODEL_SEARCH_LIMIT: usize = 8;
pub const MAX_RLM_MODEL_SEARCH_LIMIT: usize = 20;
const RLM_MODEL_ERROR_SUGGESTION_LIMIT: usize = 3;

/// One catalog model the search/match helpers work over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmModelInfo {
  pub provider: String,
  pub id: String,
  pub name: String,
}

impl RlmModelInfo {
  #[must_use]
  pub fn selector(&self) -> String {
    format!("{}/{}", self.provider, self.id)
  }
}

/// One search match returned to the kernel.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RlmModelMatch {
  pub provider: String,
  pub id: String,
  pub name: String,
  pub selector: String,
}

fn error(operation: &str, message: &str) -> anyhow::Error {
  anyhow::anyhow!("{operation} {message}")
}

/// Validate the requested subagent session name. `None` when absent.
///
/// # Errors
///
/// Returns an error, prefixed with `operation`, when the name is empty after
/// trimming or longer than the subagent name length limit.
pub fn normalize_requested_rlm_subagent_session_name(
  value: Option<&str>,
  operation: &str,
) -> anyhow::Result<Option<String>> {
  let Some(value) = value else { return Ok(None) };
  let name = value.trim();
  if name.is_empty() {
    return Err(error(operation, "name must not be empty"));
  }
  if name.chars().count() > RLM_SUBAGENT_SESSION_NAME_MAX_LENGTH {
    return Err(error(
      operation,
      &format!("name must be at most {RLM_SUBAGENT_SESSION_NAME_MAX_LENGTH} characters"),
    ));
  }
  Ok(Some(name.to_string()))
}

/// Validate the requested thinking level. `None` when absent.
///
/// # Errors
///
/// Returns an error, prefixed with `operation`, when the level is not one of
/// the supported thinking levels.
pub fn normalize_requested_rlm_subagent_thinking_level(
  value: Option<&str>,
  operation: &str,
) -> anyhow::Result<Option<&'static str>> {
  let Some(value) = value else { return Ok(None) };
  let level = value.trim().to_lowercase();
  let Some(matched) = THINKING_LEVELS
    .iter()
    .find(|candidate| **candidate == level)
  else {
    return Err(error(
      operation,
      &format!("thinking must be one of: {}", THINKING_LEVELS.join(", ")),
    ));
  };
  Ok(Some(matched))
}

/// Validate the requested model override. `None` when absent.
///
/// # Errors
///
/// Returns an error, prefixed with `operation`, when the model override is
/// empty after trimming.
pub fn normalize_requested_rlm_subagent_model(
  value: Option<&str>,
  operation: &str,
) -> anyhow::Result<Option<String>> {
  let Some(value) = value else { return Ok(None) };
  let model = value.trim();
  if model.is_empty() {
    return Err(error(operation, "model must not be empty"));
  }
  Ok(Some(model.to_string()))
}

/// A readable, collision-resistant default name usable as an
/// agent-message selector, matching the TS product.
pub fn create_default_rlm_subagent_session_name(prompt: &str, child_id: &str) -> String {
  let prompt_slug = slugify(prompt);
  let id_suffix: String = child_id
    .strip_prefix("sub-")
    .unwrap_or(child_id)
    .chars()
    .filter(char::is_ascii_alphanumeric)
    .collect();
  let id_suffix = if id_suffix.len() >= 8 {
    id_suffix[id_suffix.len() - 8..].to_string()
  } else if id_suffix.is_empty() {
    "child".to_string()
  } else {
    id_suffix
  };
  let fixed_length = "subagent--".len() + id_suffix.len();
  let budget = RLM_SUBAGENT_SESSION_NAME_MAX_LENGTH
    .saturating_sub(fixed_length)
    .max(1);
  let mut prompt_part: String = if prompt_slug.is_empty() {
    "worker".to_string()
  } else {
    prompt_slug.chars().take(budget).collect()
  };
  while prompt_part.ends_with('-') {
    prompt_part.pop();
  }
  format!("subagent-{prompt_part}-{id_suffix}")
}

/// NFKD-equivalent slug for the practical character space: Latin letters
/// decompose to their base ASCII letter (dropping diacritics), everything
/// else collapses into the separator.
fn slugify(prompt: &str) -> String {
  let mut slug = String::with_capacity(prompt.len());
  let mut last_dash = false;
  for ch in prompt.chars() {
    let mapped = ch.is_ascii().then_some(ch).or_else(|| latin_base(ch));
    if let Some(ch) = mapped {
      if ch.is_ascii_alphanumeric() {
        slug.push(ch.to_ascii_lowercase());
        last_dash = false;
      } else if !last_dash {
        slug.push('-');
        last_dash = true;
      }
    }
  }
  let trimmed = slug.trim_matches('-');
  let mut out = String::with_capacity(trimmed.len());
  out.push_str(trimmed);
  out
}

/// Lowercase Latin letters outside ASCII, as inclusive `(first, last,
/// base)` code-point rows.
const LATIN_BASES: &[(u32, u32, char)] = &[
  ('\u{00E0}' as u32, '\u{00E5}' as u32, 'a'),
  ('\u{0101}' as u32, '\u{0105}' as u32, 'a'),
  ('\u{00E6}' as u32, '\u{00E6}' as u32, 'a'),
  ('\u{00E7}' as u32, '\u{00E7}' as u32, 'c'),
  ('\u{0107}' as u32, '\u{010D}' as u32, 'c'),
  ('\u{00E8}' as u32, '\u{00EB}' as u32, 'e'),
  ('\u{0113}' as u32, '\u{011B}' as u32, 'e'),
  ('\u{00EC}' as u32, '\u{00EF}' as u32, 'i'),
  ('\u{0129}' as u32, '\u{0131}' as u32, 'i'),
  ('\u{00F1}' as u32, '\u{00F1}' as u32, 'n'),
  ('\u{0144}' as u32, '\u{0148}' as u32, 'n'),
  ('\u{00F2}' as u32, '\u{00F6}' as u32, 'o'),
  ('\u{00F8}' as u32, '\u{00F8}' as u32, 'o'),
  ('\u{014D}' as u32, '\u{0151}' as u32, 'o'),
  ('\u{015B}' as u32, '\u{0161}' as u32, 's'),
  ('\u{00F9}' as u32, '\u{00FC}' as u32, 'u'),
  ('\u{0169}' as u32, '\u{0173}' as u32, 'u'),
  ('\u{00FD}' as u32, '\u{00FF}' as u32, 'y'),
  ('\u{0177}' as u32, '\u{0177}' as u32, 'y'),
  ('\u{017A}' as u32, '\u{017E}' as u32, 'z'),
  ('\u{00F0}' as u32, '\u{00F0}' as u32, 'd'),
  ('\u{013E}' as u32, '\u{013E}' as u32, 'l'),
  ('\u{0155}' as u32, '\u{0159}' as u32, 'r'),
  ('\u{0165}' as u32, '\u{0167}' as u32, 't'),
];

fn latin_base(ch: char) -> Option<char> {
  // to_lowercase() handles non-ASCII uppercase accents; to_ascii_lowercase
  // leaves them untouched.
  let lowercase = ch.to_lowercase().next().unwrap_or(ch);
  let code = lowercase as u32;
  LATIN_BASES
    .iter()
    .find_map(|(first, last, base)| (*first..=*last).contains(&code).then_some(*base))
}

fn normalize_model_search_text(value: &str) -> String {
  value
    .to_lowercase()
    .chars()
    .filter(char::is_ascii_alphanumeric)
    .collect()
}

/// Rank and cap model matches the same way `findRlmModelMatches` does:
/// exact match, then prefix, then substring, then alphabetical order.
#[must_use]
pub fn find_rlm_model_matches(
  query: &str,
  models: &[RlmModelInfo],
  limit: usize,
) -> Vec<RlmModelMatch> {
  let fields = models.iter().map(|model| {
    (
      model.provider.as_str(),
      model.id.as_str(),
      model.name.as_str(),
    )
  });
  ranked_models(query, fields, limit)
}

/// A miss has no rank. Within each match class, selector precedes id and name.
fn search_rank(query: &str, fields: [&str; 3]) -> Option<usize> {
  if query.is_empty() {
    return Some(0);
  }
  let fields = fields.map(normalize_model_search_text);
  fields
    .iter()
    .position(|field| field == query)
    .or_else(|| {
      fields
        .iter()
        .position(|field| field.starts_with(query))
        .map(|rank| 3 + rank)
    })
    .or_else(|| {
      fields
        .iter()
        .position(|field| field.contains(query))
        .map(|rank| 6 + rank)
    })
}

/// Keep only the best `limit` hits. Catalog position breaks ties between
/// identical selectors, preserving the original stable order.
pub(crate) fn ranked_models<'a>(
  query: &str,
  models: impl Iterator<Item = (&'a str, &'a str, &'a str)>,
  limit: usize,
) -> Vec<RlmModelMatch> {
  if limit == 0 {
    return Vec::new();
  }
  let query = normalize_model_search_text(query.trim());
  let mut best = BinaryHeap::new();
  for (index, (provider, id, name)) in models.enumerate() {
    let selector = format!("{provider}/{id}");
    let Some(rank) = search_rank(&query, [&selector, id, name]) else {
      continue;
    };
    best.push((rank, selector, index, provider, id, name));
    if best.len() > limit {
      best.pop();
    }
  }
  best
    .into_sorted_vec()
    .into_iter()
    .map(|(_, selector, _, provider, id, name)| RlmModelMatch {
      provider: provider.to_owned(),
      id: id.to_owned(),
      name: if name.is_empty() { id } else { name }.to_owned(),
      selector,
    })
    .collect()
}

/// The single model a short-form reference resolves to: its unique match, or
/// the fallback when nothing matches. `None` when several match or nothing
/// resolves, so an ambiguous reference is never auto-resolved.
#[must_use]
pub fn find_unique_rlm_short_form_model_match<'a>(
  reference: &str,
  models: &'a [RlmModelInfo],
  fallback: Option<&'a RlmModelInfo>,
) -> Option<&'a RlmModelInfo> {
  let reference = reference.trim();
  if reference.is_empty() {
    return None;
  }
  let suffix = format!("/{}", reference.to_lowercase());
  let matches = |model: &&RlmModelInfo| suffix_match((&model.provider, &model.id), &suffix);
  unique_or_else(models.iter().filter(matches), || fallback.filter(matches))
}

/// A parent's exact reference needs no catalog. Otherwise the first full
/// selector wins; a short form must be unique before inheriting a parent.
///
/// # Errors
///
/// An unknown or ambiguous selector, with the closest available models.
pub fn resolve_rlm_catalog_reference(
  reference: &str,
  target: &str,
  parent: Option<&str>,
  registry: impl FnOnce() -> crate::models::ModelRegistry,
) -> anyhow::Result<String> {
  let reference = reference.trim();
  let normalized = reference.to_lowercase();
  let parent = parent.map(|model| (model, model.to_lowercase()));
  if let Some((model, _)) = parent.as_ref().filter(|(_, key)| *key == normalized) {
    return Ok((*model).to_owned());
  }
  let registry = registry();
  let models = registry.get_rlm_searchable_models();
  let catalog = models.iter().copied();
  if let Some(model) = catalog
    .clone()
    .find(|model| canonical_match(model_key(model), &normalized))
  {
    return Ok(model_reference(model));
  }
  let suffix = format!("/{normalized}");
  let matches = catalog
    .clone()
    .filter(|model| suffix_match(model_key(model), &suffix))
    .map(model_reference);
  unique_or_else(matches, || {
    parent
      .filter(|(_, key)| key.ends_with(&suffix))
      .map(|(model, _)| model.to_owned())
  })
  .ok_or_else(|| {
    let fields = catalog.map(|model| {
      (
        model.provider.as_str(),
        model.id.as_ref(),
        model.name.as_ref(),
      )
    });
    let suggestions = ranked_models(reference, fields, RLM_MODEL_ERROR_SUGGESTION_LIMIT);
    anyhow::Error::msg(unavailable_message(reference, target, suggestions))
  })
}

/// Rejection message for an unresolved model reference, with the expected
/// selector form and close matches.
#[must_use]
pub fn format_rlm_model_unavailable_error(
  reference: &str,
  target: &str,
  models: &[RlmModelInfo],
) -> String {
  let suggestions = if normalize_model_search_text(reference).is_empty() {
    Vec::new()
  } else {
    find_rlm_model_matches(reference, models, RLM_MODEL_ERROR_SUGGESTION_LIMIT)
  };
  unavailable_message(reference, target, suggestions)
}

fn unavailable_message(reference: &str, target: &str, suggestions: Vec<RlmModelMatch>) -> String {
  let mut message = format!("Requested {target} model \"{reference}\" is unavailable, unauthenticated, or expired; selectors use the form \"provider/model-id\" (e.g. \"anthropic/claude-sonnet-4-5\")");
  let mut separator = "; close matches: ";
  for model in suggestions {
    message.push_str(separator);
    message.push('"');
    message.push_str(&model.selector);
    message.push('"');
    separator = ", ";
  }
  message
}

/// Parse the `kwargs` object of a kernel host request. Missing -> empty.
pub fn kwargs_from_payload(payload: &Value) -> serde_json::Map<String, Value> {
  payload
    .get("kwargs")
    .and_then(Value::as_object)
    .cloned()
    .unwrap_or_default()
}

#[cfg(test)]
#[path = "rlm_runtime_tests.rs"]
mod tests;
