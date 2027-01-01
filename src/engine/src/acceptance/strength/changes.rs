use eukhe_durable::session::{SessionError, SessionResult};
use std::ops::Range;
use std::path::Path;

use super::super::workspace::{git, git_output, git_toplevel, EMPTY_TREE, MAX_FILES};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Changed {
  pub(crate) path: String,
  pub(super) lines: Option<Vec<Range<u32>>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unknown {
  NoRepository,
  Incomplete(String),
}

impl Unknown {
  pub(super) fn text(self) -> String {
    match self {
      Self::NoRepository => {
        "the workspace is no git repository, so the lines the task changed are unknown".to_owned()
      }
      Self::Incomplete(reason) => reason,
    }
  }
}

impl From<std::io::Error> for Unknown {
  fn from(error: std::io::Error) -> Self {
    Self::Incomplete(error.to_string())
  }
}

pub(crate) async fn baseline(cwd: &Path) -> SessionResult<Option<String>> {
  let cwd = cwd.to_path_buf();
  tokio::task::spawn_blocking(move || {
    let head = git_output(&cwd, &["rev-parse", "--verify", "--quiet", "HEAD"])
      .map_err(SessionError::other)?;
    Ok(
      head
        .map(|out| String::from_utf8_lossy(&out).trim().to_owned())
        .filter(|head| !head.is_empty()),
    )
  })
  .await
  .map_err(SessionError::other)?
}

/// # Errors
pub(crate) fn changed_lines(cwd: &Path, baseline: Option<&str>) -> Result<Vec<Changed>, Unknown> {
  let Some(_) = git_toplevel(cwd)? else {
    return Err(Unknown::NoRepository);
  };
  let base = baseline.unwrap_or(EMPTY_TREE);
  let diff = git(
    cwd,
    &[
      "diff",
      "--no-color",
      "--no-ext-diff",
      "--no-renames",
      "--relative",
      "--unified=0",
      "--dst-prefix=b/",
      base,
      "--",
    ],
  )?;
  let mut changed = hunks(&String::from_utf8_lossy(&diff))?;
  drop(diff);
  let untracked = git(cwd, &["ls-files", "--others", "--exclude-standard", "-z"])?;
  for path in untracked
    .split(|byte| *byte == 0)
    .filter(|path| !path.is_empty())
    .map(std::str::from_utf8)
  {
    if changed.len() >= MAX_FILES {
      return Err(too_many());
    }
    let path =
      path.map_err(|_| Unknown::Incomplete("cannot verify a non-UTF-8 path".to_owned()))?;
    changed.push(Changed {
      path: path.to_owned(),
      lines: None,
    });
  }
  changed.sort_unstable_by(|a, b| a.path.cmp(&b.path));
  Ok(changed)
}

fn too_many() -> Unknown {
  Unknown::Incomplete(format!(
    "more than {MAX_FILES} changed files; narrow the workspace before checking strength"
  ))
}

fn hunks(diff: &str) -> Result<Vec<Changed>, Unknown> {
  let mut files: Vec<Changed> = Vec::new();
  let mut current: Option<&str> = None;
  let mut ranges = Vec::new();
  let mut header = true;
  for line in diff.lines() {
    if line.starts_with("diff --git ") {
      header = true;
    } else if header && line.starts_with("+++ ") {
      header = false;
      if let Some(path) = current.take().filter(|_| !ranges.is_empty()) {
        files.push(Changed {
          path: path.to_owned(),
          lines: Some(std::mem::take(&mut ranges)),
        });
      }
      if files.len() >= MAX_FILES {
        return Err(too_many());
      }
      if line != "+++ /dev/null" {
        current = Some(
          line
            .strip_prefix("+++ b/")
            .ok_or_else(|| Unknown::Incomplete("cannot verify a quoted git path".to_owned()))?
            .trim_end_matches('\t'),
        );
      }
    } else if current.is_some() && line.starts_with("@@ ") {
      let range = new_range(line)
        .ok_or_else(|| Unknown::Incomplete("invalid changed line range".to_owned()))?;
      if !range.is_empty() {
        ranges.push(range);
      }
    }
  }
  if let Some(path) = current.filter(|_| !ranges.is_empty()) {
    files.push(Changed {
      path: path.to_owned(),
      lines: Some(ranges),
    });
  }
  Ok(files)
}

fn new_range(line: &str) -> Option<std::ops::Range<u32>> {
  let rest = line.strip_prefix("@@ ")?;
  let new = rest.split(' ').find_map(|word| word.strip_prefix('+'))?;
  let (start, count) = new.split_once(',').unwrap_or((new, "1"));
  let start = start.parse::<u32>().ok()?;
  let count = count.parse::<u32>().ok()?;
  Some(start..start.checked_add(count)?)
}

#[cfg(test)]
#[path = "changes_tests.rs"]
mod tests;
