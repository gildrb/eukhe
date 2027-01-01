use std::collections::HashMap;
use std::sync::LazyLock;

use fancy_regex::Regex;

use super::registry::ModelRegistry;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ReferenceLimits {
  pub(crate) context_window: u64,
  pub(crate) max_tokens: u64,
}

struct ReferenceIndex {
  exact: HashMap<String, ReferenceLimits>,
  suffix_alias: HashMap<String, ReferenceLimits>,
}

const TRAILING_MARKERS: &[&str] = &[
  "customtools",
  "cloud",
  "exacto",
  "nitro",
  "original",
  "optimized",
  "nvfp4",
  "fp8",
  "fp4",
  "bf16",
  "int8",
  "int4",
  "thinking",
  "minimal",
  "low",
  "medium",
  "high",
  "xhigh",
  "free",
  "search",
];

const TRAILING_SUFFIXES: &[&str] = &["-contributor", "-extra-high", "-none", "-max", "-wm"];

static LEADING_BRACKETED_AFFIX: LazyLock<Regex> = LazyLock::new(|| {
  Regex::new(r"^(?:(?:\[[^\[\]【】]+\]|【[^\[\]【】]+】)\s*)+").expect("a valid pattern")
});
static TRAILING_BRACKETED_AFFIX: LazyLock<Regex> = LazyLock::new(|| {
  Regex::new(r"(?:\s*(?:\[[^\[\]【】]+\]|【[^\[\]【】]+】))+$").expect("a valid pattern")
});

static INDEX: LazyLock<ReferenceIndex> = LazyLock::new(|| {
  build_index(
    ModelRegistry::built_in_catalog_models()
      .iter()
      .map(|model| {
        (
          model.id.as_ref(),
          limits_of(model.context_window, model.max_tokens),
        )
      }),
  )
});

const fn limits_of(context_window: u64, max_tokens: u64) -> ReferenceLimits {
  ReferenceLimits {
    context_window,
    max_tokens,
  }
}

fn build_index<'a>(models: impl Iterator<Item = (&'a str, ReferenceLimits)>) -> ReferenceIndex {
  let exact = largest_limits(models.filter_map(|(id, limits)| {
    let id = id.trim();
    (!id.is_empty() && !id.starts_with('@')).then(|| (id.to_lowercase(), limits))
  }));
  let suffix_alias = largest_limits(exact.iter().filter_map(|(id, &limits)| {
    let (_, suffix) = id.rsplit_once('/')?;
    (!suffix.is_empty() && !suffix.starts_with('@')).then(|| (suffix.to_owned(), limits))
  }));
  ReferenceIndex {
    exact,
    suffix_alias,
  }
}

fn largest_limits(
  models: impl Iterator<Item = (String, ReferenceLimits)>,
) -> HashMap<String, ReferenceLimits> {
  let mut by_id: HashMap<String, ReferenceLimits> = HashMap::new();
  for (id, limits) in models {
    by_id
      .entry(id)
      .and_modify(|stored| *stored = (*stored).max(limits))
      .or_insert(limits);
  }
  by_id
}

fn strip_trailing_marker(lower: &str) -> Option<&str> {
  let marker = TRAILING_MARKERS
    .iter()
    .filter(|marker| {
      lower
        .strip_suffix(*marker)
        .is_some_and(|rest| rest.ends_with(['-', ':']))
    })
    .map(|marker| marker.len() + 1);
  let suffix = TRAILING_SUFFIXES
    .iter()
    .filter(|suffix| lower.ends_with(*suffix))
    .map(|suffix| suffix.len());
  let length = marker.chain(suffix).max()?;
  (length < lower.len()).then(|| &lower[..lower.len() - length])
}

fn lookup(id: &str, index: &ReferenceIndex) -> Option<ReferenceLimits> {
  let find = |key: &str| {
    index
      .exact
      .get(key)
      .or_else(|| index.suffix_alias.get(key))
      .copied()
  };
  if let Some(limits) = find(id) {
    return Some(limits);
  }
  let dashed = id.contains(':').then(|| id.replace(':', "-"));
  let mut candidate = dashed.as_deref().unwrap_or(id);
  loop {
    if let Some(limits) = dashed.as_ref().and_then(|_| find(candidate)) {
      return Some(limits);
    }
    candidate = strip_trailing_marker(candidate)?;
    if let Some(limits) = find(&id[..candidate.len()]) {
      return Some(limits);
    }
  }
}

fn resolve(model_id: &str, index: &ReferenceIndex) -> Option<ReferenceLimits> {
  let id = model_id.trim();
  if id.starts_with('@') {
    return None;
  }
  let lowered;
  let mut id = if id.chars().any(char::is_uppercase) {
    lowered = id.to_lowercase();
    &lowered[..]
  } else {
    id
  };
  if id.contains(['[', ']', '【', '】']) {
    if let Some(limits) = index.exact.get(id) {
      return Some(*limits);
    }
    if let Some(label) = LEADING_BRACKETED_AFFIX.find(id).ok()? {
      id = &id[label.end()..];
    }
    if let Some(label) = TRAILING_BRACKETED_AFFIX.find(id).ok()? {
      id = &id[..label.start()];
    }
    if id.contains(['[', ']', '【', '】']) {
      return None;
    }
  }
  if id.starts_with('@') {
    return None;
  }
  loop {
    if let Some(limits) = lookup(id, index) {
      return Some(limits);
    }
    let (namespace, rest) = id.split_once('/')?;
    if namespace.is_empty()
      || namespace.starts_with('@')
      || namespace.contains(char::is_whitespace)
      || lookup(namespace, index).is_some()
    {
      return None;
    }
    id = rest;
  }
}

pub(crate) fn limits(model_id: &str) -> Option<ReferenceLimits> {
  resolve(model_id, &INDEX)
}

#[cfg(test)]
#[path = "reference_tests.rs"]
mod tests;
