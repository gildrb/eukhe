use std::sync::LazyLock;

use serde::Deserialize;

use super::revision::{Revision, parse_revision, parse_revision_prefix};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ModelIdentity {
  pub(crate) class: &'static str,
  pub(crate) family: Option<&'static str>,
  pub(crate) revision: Option<Revision>,
}

pub(crate) const UNKNOWN_CLASS: &str = "unknown";

#[derive(Deserialize)]
struct Rules {
  classes: Vec<Class>,
  collapse: Collapse,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Class {
  id: String,
  matchers: Vec<Matcher>,
  families: Vec<Family>,
  revision_prefixes: Vec<RevisionPrefix>,
  skip_bare: Vec<String>,
  overrides: Vec<IdentityOverride>,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
enum MatcherKind {
  Glob,
  Prefix,
  Namespace,
  Bounded,
  Exact,
}

#[derive(Deserialize)]
struct Matcher {
  kind: MatcherKind,
  token: String,
  #[serde(default)]
  bounded: bool,
}

#[derive(Deserialize)]
struct Family {
  id: String,
  glob: String,
  priority: i32,
}

#[derive(Deserialize)]
struct RevisionPrefix {
  prefix: String,
  #[serde(default)]
  anywhere: bool,
}

#[derive(Deserialize)]
struct IdentityOverride {
  model: Option<String>,
  glob: Option<String>,
  provider: Option<String>,
  logical: Option<String>,
  class: Option<String>,
  family: Option<String>,
  revision: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Collapse {
  effort_families: Vec<EffortFamily>,
  lanes: Vec<Lane>,
  suffixes: Vec<SuffixRule>,
}

#[derive(Deserialize)]
struct EffortFamily {
  provider: String,
  logical: String,
  aliases: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Lane {
  suffix: String,
  providers: Vec<String>,
  bare_prefix: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SuffixRule {
  suffix: String,
  effort: Option<String>,
  #[serde(default)]
  thinking: bool,
  except_bare_prefix: Option<String>,
}

static RULES: LazyLock<Rules> = LazyLock::new(|| {
  let mut rules: Rules = serde_json::from_str(include_str!("taxonomy.json"))
    .expect("taxonomy.json is the checked-in model identity rule set");
  for rule in rules
    .classes
    .iter_mut()
    .flat_map(|class| &mut class.overrides)
  {
    for id in [&mut rule.model, &mut rule.provider].into_iter().flatten() {
      *id = id.to_lowercase();
    }
  }
  rules
});

pub(crate) fn bare_of(id: &str) -> &str {
  id.rfind('/').map_or(id, |slash| &id[slash + 1..])
}

pub(crate) fn glob_match(pattern: &str, value: &str) -> bool {
  let Some((head, rest)) = pattern.split_once('*') else {
    return value == pattern;
  };
  let Some(mut remainder) = value.strip_prefix(head) else {
    return false;
  };
  let (middle, last) = rest.rsplit_once('*').unwrap_or(("", rest));
  for segment in middle.split('*').filter(|segment| !segment.is_empty()) {
    let Some(found) = remainder.find(segment) else {
      return false;
    };
    remainder = &remainder[found + segment.len()..];
  }
  remainder.ends_with(last)
}

fn bounded_match(value: &str, token: &str) -> bool {
  value.strip_prefix(token).is_some_and(|tail| {
    matches!(
      tail.as_bytes(),
      [] | [b'-' | b'_' | b'.' | b':' | b'0'..=b'9', ..]
    )
  })
}

fn matcher_matches(matcher: &Matcher, lower: &str, bare: &str) -> bool {
  match matcher.kind {
    MatcherKind::Exact => bare == matcher.token,
    MatcherKind::Bounded => bounded_match(bare, &matcher.token),
    MatcherKind::Namespace if matcher.bounded => lower
      .split(['/', '.', ':'])
      .any(|part| bounded_match(part, &matcher.token)),
    MatcherKind::Namespace => lower.split('/').any(|part| part == matcher.token),
    MatcherKind::Prefix => bare.starts_with(matcher.token.as_str()),
    MatcherKind::Glob => glob_match(&matcher.token, bare),
  }
}

fn non_wildcard_bytes(glob: &str) -> usize {
  glob.bytes().filter(|&byte| byte != b'*').count()
}

fn unique_best<R: Ord, T: Copy>(
  candidates: impl Iterator<Item = (R, T)>,
  same: impl Fn(T, T) -> bool,
) -> Result<Option<T>, ()> {
  let mut winner = None;
  let mut tied = false;
  for (rank, candidate) in candidates {
    match &winner {
      Some((held, previous)) if *held == rank => tied |= !same(*previous, candidate),
      Some((held, _)) if *held > rank => {}
      _ => {
        winner = Some((rank, candidate));
        tied = false;
      }
    }
  }
  if tied {
    Err(())
  } else {
    Ok(winner.map(|(_, id)| id))
  }
}

fn rank_families(class: &'static Class, subject: &str) -> Result<Option<&'static str>, ()> {
  let matches = class
    .families
    .iter()
    .filter(|family| glob_match(&family.glob, subject));
  unique_best(
    matches.map(|family| {
      let rank = (family.priority, non_wildcard_bytes(&family.glob));
      (rank, family.id.as_str())
    }),
    str::eq,
  )
}

fn strip_class_namespace<'a>(class: &Class, bare: &'a str) -> Option<&'a str> {
  let separator = bare.find(['.', ':'])?;
  if separator == 0 || separator == bare.len() - 1 {
    return None;
  }
  let namespace = &bare[..separator];
  class
    .matchers
    .iter()
    .any(|matcher| matcher.token == namespace)
    .then(|| &bare[separator + 1..])
}

fn classify_family(class: &'static Class, bare: &str) -> Option<&'static str> {
  if let Ok(family) = rank_families(class, bare) {
    return family;
  }
  strip_class_namespace(class, bare).and_then(|scoped| rank_families(class, scoped).ok().flatten())
}

fn extract_revision(class: &Class, bare: &str) -> Option<Revision> {
  if class.skip_bare.iter().any(|skip| skip == bare) {
    return None;
  }
  for rule in &class.revision_prefixes {
    let tail = if rule.anywhere {
      bare
        .find(rule.prefix.as_str())
        .map(|start| &bare[start + rule.prefix.len()..])
    } else {
      bare.strip_prefix(rule.prefix.as_str())
    };
    let Some(tail) = tail else {
      continue;
    };
    let digit = tail.find(|c: char| c.is_ascii_digit())?;
    return parse_revision_prefix(&tail[digit..]);
  }
  None
}

pub(super) fn unknown() -> ModelIdentity {
  ModelIdentity {
    class: UNKNOWN_CLASS,
    family: None,
    revision: None,
  }
}

fn classify_ranks(model: &str, pinned: Option<&str>) -> ModelIdentity {
  let lower = model.trim().to_lowercase();
  let bare = bare_of(&lower);
  let class = if let Some(id) = pinned {
    RULES.classes.iter().find(|class| class.id == id)
  } else {
    let matches = RULES
      .classes
      .iter()
      .flat_map(|class| class.matchers.iter().map(move |matcher| (class, matcher)));
    unique_best(
      matches
        .filter(|(_, matcher)| matcher_matches(matcher, &lower, bare))
        .map(|(class, matcher)| ((matcher.kind, matcher.token.len()), class)),
      |left, right| left.id == right.id,
    )
    .ok()
    .flatten()
  };
  let Some(class) = class else {
    return unknown();
  };
  ModelIdentity {
    class: &class.id,
    family: classify_family(class, bare),
    revision: extract_revision(class, bare),
  }
}

fn find_identity_override(
  lower_provider: &str,
  bare_model: &str,
) -> Option<&'static IdentityOverride> {
  let lower_bare = bare_model.to_lowercase();
  let rules = RULES.classes.iter().flat_map(|class| &class.overrides);
  let in_scope = |rule: &&IdentityOverride| {
    rule
      .provider
      .as_deref()
      .is_none_or(|scope| scope == lower_provider)
  };
  let exact = rules
    .clone()
    .filter(|rule| rule.model.as_deref() == Some(&lower_bare))
    .filter(in_scope)
    .min_by_key(|rule| rule.provider.is_none());
  exact.or_else(|| {
    let patterns = rules
      .filter(|rule| rule.model.is_none())
      .filter(in_scope)
      .filter_map(|rule| rule.glob.as_deref().map(|glob| (rule, glob)))
      .filter(|(_, glob)| glob_match(glob, &lower_bare))
      .map(|(rule, glob)| ((rule.provider.is_some(), non_wildcard_bytes(glob)), rule));
    unique_best(patterns, |_, _| false).ok().flatten()
  })
}

fn longest_suffix_rule(subject: &str, effort_only: bool) -> Option<&'static SuffixRule> {
  let subject_bare = bare_of(subject);
  RULES
    .collapse
    .suffixes
    .iter()
    .filter(|rule| !effort_only || rule.effort.is_some())
    .filter(|rule| subject.ends_with(rule.suffix.as_str()))
    .filter(|rule| {
      rule
        .except_bare_prefix
        .as_deref()
        .is_none_or(|except| !subject_bare.starts_with(except))
    })
    .min_by_key(|rule| std::cmp::Reverse(rule.suffix.len()))
}

fn effort_family(lower_provider: &str, lower: &str) -> Option<&'static EffortFamily> {
  RULES.collapse.effort_families.iter().find(|family| {
    family.provider == lower_provider && family.aliases.iter().any(|alias| alias == lower)
  })
}

fn id_prefix<'a>(model: &'a str, lower: &str, end: usize) -> std::borrow::Cow<'a, str> {
  use std::borrow::Cow;
  model
    .get(..end)
    .filter(|_| model.len() == lower.len())
    .map_or_else(|| Cow::Owned(lower[..end].to_owned()), Cow::Borrowed)
}

#[must_use]
pub fn thinking_variant_logical_id<'a>(
  provider: &str,
  model: &'a str,
) -> Option<std::borrow::Cow<'a, str>> {
  let lower = model.to_lowercase();
  if effort_family(&provider.to_lowercase(), &lower).is_some() {
    return None;
  }
  let rule = longest_suffix_rule(&lower, false).filter(|rule| rule.thinking)?;
  Some(id_prefix(model, &lower, lower.len() - rule.suffix.len()))
}

fn collapse_variant_id<'a>(lower_provider: &str, model: &'a str) -> std::borrow::Cow<'a, str> {
  use std::borrow::Cow;
  let collapse = &RULES.collapse;
  let lower = model.to_lowercase();
  if let Some(family) = effort_family(lower_provider, &lower) {
    return Cow::Owned(family.logical.clone());
  }
  let prefix = |end: usize| id_prefix(model, &lower, end);
  if let Some(rule) = longest_suffix_rule(&lower, false) {
    return prefix(lower.len() - rule.suffix.len());
  }
  for lane in &collapse.lanes {
    if !lane.providers.iter().any(|id| id == lower_provider)
      || !lower.ends_with(lane.suffix.as_str())
    {
      continue;
    }
    let trimmed = &lower[..lower.len() - lane.suffix.len()];
    if lane
      .bare_prefix
      .as_deref()
      .is_some_and(|bare_prefix| !bare_of(trimmed).starts_with(bare_prefix))
    {
      continue;
    }
    let Some(rule) = longest_suffix_rule(trimmed, true) else {
      continue;
    };
    let base = prefix(trimmed.len() - rule.suffix.len());
    if base.is_empty() || base.ends_with('/') {
      continue;
    }
    let lane_tail = model
      .get(trimmed.len()..)
      .unwrap_or_else(|| &lower[trimmed.len()..]);
    return Cow::Owned(format!("{base}{lane_tail}"));
  }
  Cow::Borrowed(model)
}

pub(crate) fn classify_model(provider: &str, model_id: &str) -> ModelIdentity {
  let trimmed = model_id.trim();
  let lower_provider = provider.to_lowercase();
  if let Some(found) = find_identity_override(&lower_provider, bare_of(trimmed)) {
    let logical = found.logical.as_deref().unwrap_or(trimmed);
    let identity = classify_ranks(logical, found.class.as_deref());
    return ModelIdentity {
      family: found.family.as_deref().or(identity.family),
      revision: found
        .revision
        .as_deref()
        .map_or(identity.revision, parse_revision),
      ..identity
    };
  }
  if trimmed.len() == model_id.len() {
    classify_ranks(&collapse_variant_id(&lower_provider, trimmed), None)
  } else {
    classify_ranks(trimmed, None)
  }
}

#[cfg(test)]
#[path = "taxonomy_tests.rs"]
mod tests;
