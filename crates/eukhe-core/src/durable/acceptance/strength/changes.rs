use std::path::Path;

use super::super::workspace::{git, EMPTY_TREE};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Changed {
  pub(crate) path: String,
  pub(crate) lines: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unknown {
  NoRepository,
  NoDiff(String),
}

impl Unknown {
  pub(crate) fn text(&self) -> String {
    match self {
      Self::NoRepository => {
        "the workspace is no git repository, so the lines the task changed are unknown".to_owned()
      }
      Self::NoDiff(baseline) => {
        format!("git could not diff the workspace against {baseline}")
      }
    }
  }
}

pub(crate) async fn baseline(cwd: &Path) -> Option<String> {
  let cwd = cwd.to_path_buf();
  tokio::task::spawn_blocking(move || {
    git(&cwd, &["rev-parse", "--verify", "--quiet", "HEAD"])
      .map(|out| String::from_utf8_lossy(&out).trim().to_owned())
      .filter(|head| !head.is_empty())
  })
  .await
  .ok()
  .flatten()
}

/// # Errors
pub(crate) fn changed_lines(cwd: &Path, baseline: Option<&str>) -> Result<Vec<Changed>, Unknown> {
  let Some(_) = git(cwd, &["rev-parse", "--show-toplevel"]) else {
    return Err(Unknown::NoRepository);
  };
  let base = baseline.unwrap_or(EMPTY_TREE);
  let Some(diff) = git(
    cwd,
    &[
      "diff",
      "--no-color",
      "--no-ext-diff",
      "--no-renames",
      "--relative",
      "--unified=0",
      base,
      "--",
    ],
  ) else {
    return Err(::core::convert::Into::into(Unknown::NoDiff(
      base.to_owned(),
    )));
  };
  let mut changed = hunks(&String::from_utf8_lossy(&diff));
  let untracked =
    git(cwd, &["ls-files", "--others", "--exclude-standard", "-z"]).unwrap_or_default();
  for path in untracked
    .split(|byte| *byte == 0)
    .filter(|path| !path.is_empty())
    .map(|path| String::from_utf8_lossy(path).into_owned())
  {
    let Ok(text) = std::fs::read_to_string(cwd.join(&path)) else {
      continue;
    };
    let count = u32::try_from(text.lines().count()).unwrap_or(u32::MAX);
    changed.push(Changed {
      path,
      lines: (1..=count).collect(),
    });
  }
  changed.sort_by(|a, b| a.path.cmp(&b.path));
  Ok(changed)
}

fn hunks(diff: &str) -> Vec<Changed> {
  let mut files: Vec<Changed> = Vec::new();
  let mut current: Option<Changed> = None;
  for line in diff.lines() {
    if let Some(path) = line.strip_prefix("+++ ") {
      files.extend(current.take().filter(|file| !file.lines.is_empty()));
      current = path.strip_prefix("b/").map(|path| Changed {
        path: path.to_owned(),
        lines: Vec::new(),
      });
    } else if let (Some(file), Some(range)) = (current.as_mut(), new_range(line)) {
      file.lines.extend(range);
    }
  }
  files.extend(current.filter(|file| !file.lines.is_empty()));
  files
}

fn new_range(line: &str) -> Option<std::ops::Range<u32>> {
  let rest = line.strip_prefix("@@ ")?;
  let new = rest.split(' ').find_map(|word| word.strip_prefix('+'))?;
  let (start, count) = new.split_once(',').unwrap_or((new, "1"));
  let start = start.parse::<u32>().ok()?;
  let count = count.parse::<u32>().ok()?;
  Some(start..start.saturating_add(count))
}

#[cfg(test)]
#[path = "changes_tests.rs"]
mod tests;
