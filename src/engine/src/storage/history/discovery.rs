use std::path::{Path, PathBuf};

use super::manager::read_session_header_checked;

pub(crate) type ListingResult<T> = Result<T, SessionSelectorError>;

pub(crate) struct ListingBudget(usize);

impl ListingBudget {
  pub(crate) fn new() -> Self {
    Self(32 * 1024 * 1024)
  }

  pub(crate) fn covers(&self, bytes: u64) -> bool {
    usize::try_from(bytes).is_ok_and(|bytes| bytes <= self.0)
  }

  pub(crate) fn charge(&mut self, bytes: usize) -> ListingResult<()> {
    self.0 = self
      .0
      .checked_sub(bytes)
      .ok_or(SessionSelectorError::CatalogLimit)?;
    Ok(())
  }
}

const SUGGESTION_MIN_LENGTH: usize = 4;

#[derive(Debug, Clone)]
pub struct SessionHeaderInfo {
  pub path: PathBuf,
  pub id: String,
  pub cwd: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedSession {
  Path(PathBuf),
  Local(PathBuf),
  Global { path: PathBuf, cwd: PathBuf },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionSelectorError {
  CatalogLimit,
  HeaderLimit(PathBuf),
  NotFound {
    selector: String,
    suggestion: Option<String>,
  },
  Ambiguous {
    selector: String,
    matches: Vec<String>,
  },
}

impl SessionSelectorError {
  #[must_use]
  pub fn message(&self) -> String {
    match self {
      Self::CatalogLimit => "Saved session metadata exceeds 32 MiB; use an explicit session path or move older sessions to another directory".to_owned(),
      Self::HeaderLimit(path) => format!("Session header exceeds 16 MiB: {}; move the file out of the listing directory", path.display()),
      SessionSelectorError::NotFound { selector, .. } => {
        format!("No session found matching '{selector}'")
      }
      SessionSelectorError::Ambiguous { selector, matches } => {
        format!(
          "Ambiguous saved session \"{selector}\": matches {}",
          matches.join(", ")
        )
      }
    }
  }

  #[must_use]
  pub fn suggestion(&self) -> Option<String> {
    let SessionSelectorError::NotFound {
      suggestion: Some(suggestion),
      ..
    } = self
    else {
      return None;
    };
    Some(format!(" Did you mean '{suggestion}'?"))
  }
}

impl std::fmt::Display for SessionSelectorError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.message())
  }
}

impl std::error::Error for SessionSelectorError {}

fn normalize_session_id(id: &str) -> String {
  id.replace('-', "").to_lowercase()
}

#[must_use]
pub fn normalize_hex_session_id(id: &str) -> Option<String> {
  let normalized = normalize_session_id(id);
  (!normalized.is_empty() && normalized.bytes().all(|b| b.is_ascii_hexdigit()))
    .then_some(normalized)
}

#[must_use]
pub fn tail(value: &str, length: usize) -> String {
  if value.chars().count() > length {
    let skip = value.chars().count() - length;
    value.chars().skip(skip).collect()
  } else {
    value.to_string()
  }
}

#[must_use]
pub fn looks_like_session_path(selector: &str) -> bool {
  selector.contains('/')
    || selector.contains('\\')
    || selector
      .rsplit_once('.')
      .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("jsonl"))
}

fn normalize_cwd(cwd: &Path) -> PathBuf {
  std::path::absolute(cwd).unwrap_or_else(|_| cwd.to_path_buf())
}

pub(crate) fn session_cwd_matches(session_cwd: &str, cwd: &Path) -> bool {
  !session_cwd.is_empty() && normalize_cwd(Path::new(session_cwd)) == normalize_cwd(cwd)
}

pub(crate) fn scan_session_headers(session_dir: &Path) -> ListingResult<Vec<SessionHeaderInfo>> {
  let mut budget = ListingBudget::new();
  let mut headers = Vec::new();
  let Ok(entries) = std::fs::read_dir(session_dir) else {
    return Ok(headers);
  };
  for entry in entries.flatten() {
    let path = entry.path();
    if path.extension().and_then(|ext| ext.to_str()) != Some("jsonl") {
      continue;
    }
    if let Some(header) =
      read_session_header_checked(&path)?.filter(|header| !header.cwd.is_empty())
    {
      budget.charge(512 + path.capacity() + header.id.len() + header.cwd.capacity())?;
      headers.push(SessionHeaderInfo {
        path,
        id: header.id.to_string(),
        cwd: header.cwd,
      });
    }
  }
  Ok(headers)
}

fn matches_saved_session_selector(candidate: &str, selector: &str) -> bool {
  let normalized_candidate = normalize_hex_session_id(candidate);
  let normalized_selector = normalize_hex_session_id(selector);
  normalized_candidate.zip(normalized_selector).map_or_else(
    || candidate.starts_with(selector),
    |(candidate, selector)| candidate.starts_with(&selector) || candidate.ends_with(&selector),
  )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SavedSessionMatch<'a, T> {
  Local(&'a T),
  Global(&'a T),
}

fn resolve_unique_match<'a, T>(
  selector: &str,
  mut matches: impl Iterator<Item = &'a T>,
  id: impl Fn(&T) -> &str,
) -> Result<Option<&'a T>, SessionSelectorError> {
  let Some(first) = matches.next() else {
    return Ok(None);
  };
  let Some(second) = matches.next() else {
    return Ok(Some(first));
  };
  Err(SessionSelectorError::Ambiguous {
    selector: selector.to_string(),
    matches: [first, second]
      .into_iter()
      .chain(matches)
      .map(|session| id(session).to_owned())
      .collect(),
  })
}

fn resolve_tier<'a, T>(
  selector: &str,
  sessions: &'a [T],
  local: &[&'a T],
  id: impl Fn(&T) -> &str + Copy,
  matches: impl Fn(&&T) -> bool,
) -> Result<Option<SavedSessionMatch<'a, T>>, SessionSelectorError> {
  let local_matches = local.iter().copied().filter(&matches);
  if let Some(session) = resolve_unique_match(selector, local_matches, id)? {
    return Ok(Some(SavedSessionMatch::Local(session)));
  }
  resolve_unique_match(selector, sessions.iter().filter(matches), id)
    .map(|matched| matched.map(SavedSessionMatch::Global))
}

/// # Errors
pub(crate) fn match_saved_session<'a, T>(
  selector: &str,
  sessions: &'a [T],
  id: impl Fn(&T) -> &str + Copy,
  is_local: impl Fn(&T) -> bool,
) -> Result<SavedSessionMatch<'a, T>, SessionSelectorError> {
  let local: Vec<&T> = sessions
    .iter()
    .filter(|session| is_local(session))
    .collect();

  let normalized_selector = normalize_session_id(selector);
  let exact = |session: &&T| normalize_session_id(id(session)) == normalized_selector;
  if let Some(matched) = resolve_tier(selector, sessions, &local, id, exact)? {
    return Ok(matched);
  }

  let partial = |session: &&T| matches_saved_session_selector(id(session), selector);
  if let Some(matched) = resolve_tier(selector, sessions, &local, id, partial)? {
    return Ok(matched);
  }

  Err(SessionSelectorError::NotFound {
    selector: selector.to_string(),
    suggestion: find_closest_session_id(selector, sessions.iter().map(id)),
  })
}

/// # Errors
pub fn resolve_session_path(
  selector: &str,
  cwd: &Path,
  session_dir: &Path,
) -> Result<ResolvedSession, SessionSelectorError> {
  if looks_like_session_path(selector) {
    return Ok(ResolvedSession::Path(PathBuf::from(selector)));
  }
  let headers = scan_session_headers(session_dir)?;
  let matched = match_saved_session(
    selector,
    &headers,
    |header| header.id.as_ref(),
    |header| session_cwd_matches(&header.cwd, cwd),
  )?;
  Ok(match matched {
    SavedSessionMatch::Local(header) => ResolvedSession::Local(header.path.clone()),
    SavedSessionMatch::Global(header) => ResolvedSession::Global {
      path: header.path.clone(),
      cwd: PathBuf::from(&header.cwd),
    },
  })
}

fn find_closest_session_id<'a>(
  selector: &str,
  ids: impl Iterator<Item = &'a str>,
) -> Option<String> {
  let normalized_selector = normalize_session_id(selector);
  if normalized_selector.len() < SUGGESTION_MIN_LENGTH {
    return None;
  }

  let mut unique_ids: Vec<&str> = ids.collect();
  unique_ids.sort_unstable();
  unique_ids.dedup();

  let normalized_selector: Vec<char> = normalized_selector.chars().collect();
  let mut closest: Option<(&str, usize)> = None;
  let mut tied = false;
  for id in unique_ids {
    let normalized_id: Vec<char> = normalize_session_id(id).chars().collect();
    let length = normalized_selector.len().min(normalized_id.len());
    let prefix_distance = edit_distance(&normalized_selector, &normalized_id[..length]);
    let suffix_distance = edit_distance(
      &normalized_selector,
      &normalized_id[normalized_id.len() - length..],
    );
    let distance = prefix_distance.min(suffix_distance);
    let improved = closest.as_ref().is_none_or(|(_, best)| distance < *best);
    if improved {
      closest = Some((id, distance));
      tied = false;
    } else if closest.as_ref().is_some_and(|(_, best)| distance == *best) {
      tied = true;
    }
  }

  let maximum_distance = (normalized_selector.len() / 5).max(1);
  closest
    .filter(|(_, distance)| !tied && *distance <= maximum_distance)
    .map(|(id, _)| id.to_owned())
}

fn edit_distance(left: &[char], right: &[char]) -> usize {
  let left_len = left.len();
  let right_len = right.len();
  let mut previous: Vec<usize> = (0..=right_len).collect();
  for left_index in 1..=left_len {
    let mut diagonal = previous[0];
    previous[0] = left_index;
    for right_index in 1..=right_len {
      let above = previous[right_index];
      previous[right_index] = (previous[right_index] + 1)
        .min(previous[right_index - 1] + 1)
        .min(diagonal + usize::from(left[left_index - 1] != right[right_index - 1]));
      diagonal = above;
    }
  }
  previous[right_len]
}

#[cfg(test)]
#[path = "discovery_tests.rs"]
mod tests;
