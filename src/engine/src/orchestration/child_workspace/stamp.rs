use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::files::{self, Listing};
use super::ChildWorkspace;

const NAMED_PATHS: usize = 8;

const EUKHE_DIR: &str = ".eukhe";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stat {
  inode: u64,
  len: u64,
  mode: u32,
  modified: (i64, i64),
  changed: (i64, i64),
}

impl Stat {
  fn of(meta: &fs::Metadata) -> Self {
    Self {
      inode: meta.ino(),
      len: meta.size(),
      mode: meta.mode(),
      modified: (meta.mtime(), meta.mtime_nsec()),
      changed: (meta.ctime(), meta.ctime_nsec()),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TreeStamp {
  Taken(Vec<(PathBuf, Stat)>),
  Missing(String),
}

impl TreeStamp {
  #[tracing::instrument(level = "debug")]
  pub(crate) async fn take(dir: &Path) -> Self {
    let git = if ChildWorkspace::copy_at(dir).is_some() {
      None
    } else {
      match files::git_paths(dir, &[]).await {
        Ok(paths) => paths,
        Err(error) => return Self::Missing(format!("{} cannot be listed: {error}", dir.display())),
      }
    };
    let dir = dir.to_path_buf();
    tokio::task::spawn_blocking(move || {
      let paths = match git {
        Some(paths) => paths,
        None => match files::walk(&dir, Listing::NotIgnored, Vec::new()) {
          Ok(paths) => paths,
          Err(error) => {
            return Self::Missing(format!("{} cannot be listed: {error}", dir.display()))
          }
        },
      };
      stats(&dir, paths)
    })
    .await
    .unwrap_or_else(|error| Self::Missing(format!("the stat task failed: {error}")))
  }

  #[must_use]
  pub(crate) fn drift(&self, after: &Self) -> WorkspaceDrift {
    match (self, after) {
      (Self::Taken(before), Self::Taken(after)) => compare(before, after),
      (Self::Missing(reason), _) | (Self::Taken(_), Self::Missing(reason)) => {
        WorkspaceDrift::Unknown {
          reason: reason.clone(),
        }
      }
    }
  }
}

fn compare(mut before: &[(PathBuf, Stat)], mut after: &[(PathBuf, Stat)]) -> WorkspaceDrift {
  let mut count = 0;
  let mut paths = Vec::new();
  loop {
    let path = match (before.first(), after.first()) {
      (None, None) => break,
      (Some((path, _)), None) => {
        before = &before[1..];
        path
      }
      (None, Some((path, _))) => {
        after = &after[1..];
        path
      }
      (Some((a, old)), Some((b, new))) => match a.cmp(b) {
        Ordering::Less => {
          before = &before[1..];
          a
        }
        Ordering::Greater => {
          after = &after[1..];
          b
        }
        Ordering::Equal => {
          before = &before[1..];
          after = &after[1..];
          if old == new {
            continue;
          }
          a
        }
      },
    };
    count += 1;
    if paths.len() < NAMED_PATHS {
      paths.push(path.to_string_lossy().into_owned());
    }
  }
  if count == 0 {
    WorkspaceDrift::Held
  } else {
    WorkspaceDrift::Changed { count, paths }
  }
}

fn stats(dir: &Path, paths: BTreeSet<PathBuf>) -> TreeStamp {
  let mut stamp = Vec::with_capacity(paths.len());
  for path in paths {
    if path.starts_with(EUKHE_DIR) {
      continue;
    }
    match files::listed(fs::symlink_metadata(dir.join(&path))) {
      Ok(Some(meta)) => stamp.push((path, Stat::of(&meta))),
      Ok(None) => {}
      Err(error) => {
        return TreeStamp::Missing(format!("{} cannot be read: {error}", path.display()))
      }
    }
  }
  TreeStamp::Taken(stamp)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum WorkspaceDrift {
  Held,
  Changed { count: u64, paths: Vec<String> },
  Unknown { reason: String },
}

impl WorkspaceDrift {
  #[must_use]
  pub fn unrecorded() -> Self {
    Self::Unknown {
      reason: "not recorded".to_owned(),
    }
  }

  #[must_use]
  pub fn text(&self, what: &str) -> Option<String> {
    let Self::Changed { count, paths } = self else {
      if let Self::Unknown { reason } = self {
        return Some(format!(
          "Whether the workspace changed while {what} ran is unknown: {reason}."
        ));
      }
      return None;
    };
    let more = if *count > paths.len() as u64 {
      ", …"
    } else {
      ""
    };
    let noun = if *count == 1 { "path" } else { "paths" };
    Some(format!(
            "The workspace changed while {what} ran ({count} {noun}: {}{more}): its result judged no single tree state.",
            paths.join(", ")
        ))
  }
}
