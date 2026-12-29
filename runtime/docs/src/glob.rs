mod ranking;

use std::{
  fs,
  num::NonZeroUsize,
  path::{Path, PathBuf},
  time::{Duration, Instant, UNIX_EPOCH},
};

use globset::GlobBuilder;

use self::ranking::{Page, Ranking};
use crate::{
  gate::{Access, AccessGate, AccessRefusal},
  notice::{Notice, NoticeKind, Tally},
  path_tree::format_grouped_paths,
  scope::{
    glob_start, normalize_path_input, search_target, split_top_level_semicolons,
    workspace_relative, SearchWalk,
  },
};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GlobRequest {
  pub path: String,
  pub hidden: bool,
  pub gitignore: bool,
  pub limit: Option<NonZeroUsize>,
  pub skip: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum GlobError {
  #[error("`path` must contain non-empty globs or paths")]
  EmptyPath,
  #[error("Searching from root directory '/' is not allowed")]
  RootSearch,
  #[error("Path not found: {}", .paths.join(", "))]
  PathNotFound { paths: Vec<String> },
  #[error("Path is not a directory: {path}")]
  PathNotDirectory { path: String },
  #[error("{scheme}:// targets are not supported yet")]
  UnsupportedScheme { scheme: String },
  #[error("invalid glob pattern {pattern}: {source}")]
  InvalidPattern {
    pattern: String,
    #[source]
    source: globset::Error,
  },
  #[error("Did not list {path}: {reason}")]
  Refused {
    path: String,
    #[source]
    reason: AccessRefusal,
  },
  #[error(transparent)]
  Workspace(#[from] std::io::Error),
  #[error("glob result escaped the canonical traversal root")]
  EscapedRoot,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GlobMatch {
  pub path: String,
  pub modified_ms: u64,
  pub is_dir: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GlobOutput {
  pub matches: Vec<GlobMatch>,
  pub missing_paths: Vec<String>,
  pub timed_out: bool,
  pub truncated: bool,
  pub skip: u64,
  pub next_skip: Option<u64>,
  pub notices: Vec<Notice>,
  pub text: String,
}

impl GlobOutput {
  #[must_use]
  pub fn render(&self) -> String {
    crate::notice::with_notices(self.text.clone(), &self.notices)
  }
}

/// # Errors
pub(crate) fn glob(
  cwd: &Path,
  request: &GlobRequest,
  gate: &dyn AccessGate,
) -> Result<GlobOutput, GlobError> {
  glob_until(cwd, request, gate, DEFAULT_TIMEOUT)
}

struct Target {
  pattern: Option<String>,
  is_dir: bool,
  canonical: PathBuf,
  visible_root: Option<PathBuf>,
}

#[allow(
  clippy::too_many_lines,
  reason = "one listing in order: resolve each target, gate it, walk, page, render"
)]
fn glob_until(
  cwd: &Path,
  request: &GlobRequest,
  gate: &dyn AccessGate,
  timeout: Duration,
) -> Result<GlobOutput, GlobError> {
  let raw = normalize_path_input(&request.path);
  if raw.is_empty() {
    return Err(GlobError::EmptyPath);
  }
  let root = fs::canonicalize(cwd)?;
  let inputs = split_inputs(&root, raw)?;
  if inputs
    .iter()
    .any(|input| input.bytes().all(|byte| byte == b'/'))
  {
    return Err(GlobError::RootSearch);
  }
  if let Some(scheme) = inputs.iter().find_map(|input| crate::url::scheme_of(input)) {
    return Err(GlobError::UnsupportedScheme { scheme });
  }

  let multi_target = inputs.len() > 1;
  let mut missing_paths = Vec::new();
  let mut targets = Vec::new();
  let mut found_paths = 0_usize;
  for input in inputs {
    let (base, pattern, target_path, metadata) =
      if let Some((literal, metadata)) = search_target(&root, &input)? {
        (input.clone(), None, literal, metadata)
      } else {
        let (base, pattern) = parse_find_pattern(&input);
        if base.bytes().all(|byte| byte == b'/') {
          return Err(GlobError::RootSearch);
        }
        let Some((target_path, metadata)) = search_target(&root, &base)? else {
          missing_paths.push(input);
          continue;
        };
        (base, pattern, target_path, metadata)
      };
    let canonical = fs::canonicalize(&target_path)?;
    let resolved = eukhe_platform::path_policy::resolve(&canonical);
    gate
      .check(Access::List, &resolved, &input)
      .map_err(|reason| GlobError::Refused {
        path: input.clone(),
        reason,
      })?;
    let visible_root = (Path::new(&base).is_absolute() && !canonical.starts_with(&root))
      .then(|| crate::path::lexical_normalize(&target_path));
    found_paths += 1;
    if (!metadata.is_file() && !metadata.is_dir()) || (pattern.is_some() && !metadata.is_dir()) {
      if multi_target {
        continue;
      }
      return Err(GlobError::PathNotDirectory { path: input });
    }
    targets.push(Target {
      pattern,
      is_dir: metadata.is_dir(),
      canonical,
      visible_root,
    });
  }
  if found_paths == 0 {
    return Err(GlobError::PathNotFound {
      paths: missing_paths,
    });
  }

  let deadline = Instant::now() + timeout;
  let mut ranking = Ranking::open(request.skip, request.limit);
  let mut timed_out = false;
  let mut excluded = Tally::default();
  let mut unreadable = Tally::default();
  for target in targets {
    if Instant::now() >= deadline {
      timed_out = true;
      break;
    }
    if !target.is_dir {
      let metadata = fs::metadata(&target.canonical)?;
      let modified_ms = modified_ms(&metadata);
      ranking.meet(modified_ms, || {
        display_path(
          &root,
          &target.canonical,
          target.visible_root.as_deref(),
          &target.canonical,
        )
      })?;
      continue;
    }
    let pattern = target.pattern.as_deref().unwrap_or("**/*");
    let outcome = walk_target(&root, &target, pattern, request, &mut ranking, deadline)?;
    excluded.absorb(outcome.excluded);
    unreadable.absorb(outcome.unreadable);
    if outcome.timed_out {
      timed_out = true;
      break;
    }
  }
  let Page {
    matches,
    next_skip,
    past_end,
  } = ranking.page();

  let mut notices = Vec::new();
  if timed_out {
    let millis = timeout.as_millis();
    let elapsed = if millis.is_multiple_of(1_000) {
      format!("{}s", millis / 1_000)
    } else {
      format!("{:.1}s", timeout.as_secs_f64())
    };
    notices.push(Notice::warn(
      NoticeKind::Timeout,
      format!(
        "Glob reached its {elapsed} timeout after finding {} partial matches",
        matches.len()
      ),
    ));
  }
  if let Some(ranked) = past_end {
    notices.push(Notice::warn(
      NoticeKind::RangeOutOfBounds,
      format!("skip={} is past the end of {ranked} paths", request.skip),
    ));
  }
  if let Some(next_skip) = next_skip {
    notices.push(Notice {
      continuation: Some(format!("skip={next_skip}")),
      ..Notice::info(
        NoticeKind::Pagination,
        format!(
          "paths {}-{next_skip} shown; more follow (newest first)",
          request.skip.saturating_add(1)
        ),
      )
    });
  }
  notices.extend(excluded.warning(
    NoticeKind::Skipped,
    "excluded directories not listed (`.git` always; `node_modules` unless the pattern names it)",
  ));
  notices.extend(unreadable.warning(
    NoticeKind::Skipped,
    "entries skipped (the walk could not read them)",
  ));
  notices.extend(Notice::missing_paths(&missing_paths));
  let text = if matches.is_empty() {
    if timed_out {
      String::new()
    } else {
      "No files found matching pattern".to_owned()
    }
  } else {
    let paths: Vec<&str> = matches.iter().map(|entry| entry.path.as_str()).collect();
    format_grouped_paths(&paths)
  };
  Ok(GlobOutput {
    matches,
    missing_paths,
    timed_out,
    truncated: next_skip.is_some() || timed_out,
    skip: request.skip,
    next_skip,
    notices,
    text,
  })
}

fn split_inputs(root: &Path, raw: &str) -> Result<Vec<String>, GlobError> {
  if fs::metadata(root.join(raw)).is_ok() {
    return Ok(vec![raw.to_owned()]);
  }
  let parts = split_top_level_semicolons(raw);
  if parts.len() == 1 {
    return Ok(vec![raw.to_owned()]);
  }
  let inputs: Vec<String> = parts
    .into_iter()
    .map(normalize_path_input)
    .filter(|entry| !entry.is_empty())
    .map(str::to_owned)
    .collect();
  if inputs.is_empty() {
    Err(GlobError::EmptyPath)
  } else {
    Ok(inputs)
  }
}

fn parse_find_pattern(input: &str) -> (String, Option<String>) {
  let normalized = input.replace('\\', "/");
  let Some(start) = glob_start(&normalized) else {
    return (normalized, None);
  };
  if start == 0 {
    let pattern = if normalized.starts_with("**/") {
      normalized
    } else {
      format!("**/{normalized}")
    };
    return (".".to_owned(), Some(pattern));
  }
  let (base, pattern) = normalized.split_at(start);
  (base[..start - 1].to_owned(), Some(pattern.to_owned()))
}

struct WalkOutcome {
  timed_out: bool,
  excluded: Tally,
  unreadable: Tally,
}

#[allow(
  clippy::too_many_lines,
  reason = "one walk: build, filter, feed the ranking, and count the skipped entries"
)]
fn walk_target(
  root: &Path,
  target: &Target,
  pattern: &str,
  request: &GlobRequest,
  ranking: &mut Ranking,
  deadline: Instant,
) -> Result<WalkOutcome, GlobError> {
  let pattern_matcher = GlobBuilder::new(pattern)
    .literal_separator(true)
    .build()
    .map_err(|source| GlobError::InvalidPattern {
      pattern: pattern.to_owned(),
      source,
    })?
    .compile_matcher();
  let mentions_node_modules = pattern.contains("node_modules");
  let max_depth = if pattern.split('/').any(|segment| segment == "**") {
    None
  } else {
    Some(
      pattern
        .split('/')
        .filter(|segment| !segment.is_empty())
        .count()
        .max(1),
    )
  };
  let mut walk = SearchWalk::new(
    &target.canonical,
    root,
    request.gitignore,
    mentions_node_modules,
  );
  let mut timed_out = false;
  let mut unreadable = Tally::default();
  for entry in walk
    .builder
    .hidden(!request.hidden)
    .max_depth(max_depth)
    .build()
  {
    if Instant::now() >= deadline {
      timed_out = true;
      break;
    }
    let entry = match entry {
      Ok(entry) => entry,
      Err(error) => {
        unreadable.add(|| error.to_string());
        continue;
      }
    };
    if entry.depth() == 0 {
      continue;
    }
    let Ok(relative) = entry.path().strip_prefix(&target.canonical) else {
      continue;
    };
    if !pattern_matcher.is_match(relative.to_string_lossy().replace('\\', "/")) {
      continue;
    }
    let is_dir = entry.file_type().is_some_and(|kind| kind.is_dir());
    let modified_ms = entry
      .metadata()
      .map_or(0, |metadata| modified_ms(&metadata));
    ranking.meet(modified_ms, || {
      let mut path = display_path(
        root,
        &target.canonical,
        target.visible_root.as_deref(),
        entry.path(),
      )?;
      if is_dir {
        path.push('/');
      }
      Ok(path)
    })?;
  }
  timed_out |= Instant::now() >= deadline;
  let excluded = walk.into_excluded();
  Ok(WalkOutcome {
    timed_out,
    excluded,
    unreadable,
  })
}

fn display_path(
  root: &Path,
  canonical_root: &Path,
  visible_root: Option<&Path>,
  path: &Path,
) -> Result<String, GlobError> {
  if let (false, Some(visible_root)) = (path.starts_with(root), visible_root) {
    let Ok(relative) = path.strip_prefix(canonical_root) else {
      return Err(::core::convert::Into::into(GlobError::EscapedRoot));
    };
    return Ok(
      visible_root
        .join(relative)
        .to_string_lossy()
        .replace('\\', "/"),
    );
  }
  Ok(workspace_relative(root, path)?)
}

fn modified_ms(metadata: &fs::Metadata) -> u64 {
  metadata
    .modified()
    .ok()
    .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
    .map_or(0, |duration| {
      u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
    })
}

#[cfg(test)]
mod tests;
