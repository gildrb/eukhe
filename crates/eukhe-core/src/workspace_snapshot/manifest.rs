use std::path::{Component, Path};

use serde::{Deserialize, Serialize};

pub const MANIFEST_VERSION: u32 = 2;

pub const MANIFEST_FILE: &str = "manifest.json";

pub const BLOBS_DIR: &str = "blobs";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CapturedEntry {
  File {
    path: String,
    status: String,
    sha256: String,
    bytes: u64,
    executable: bool,
  },
  Symlink {
    path: String,
    status: String,
    target: String,
  },
  Deleted {
    path: String,
    status: String,
  },
}

impl CapturedEntry {
  #[must_use]
  pub fn path(&self) -> &str {
    match self {
      CapturedEntry::File { path, .. }
      | CapturedEntry::Symlink { path, .. }
      | CapturedEntry::Deleted { path, .. } => path,
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExcludeReason {
  Secret,
  EscapingSymlink,
  NestedRepository,
  Submodule,
  NotRegularFile,
  SymlinkedAncestor,
  SkipWorktree,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcludedEntry {
  pub path: String,
  pub reason: ExcludeReason,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Baseline {
  HeadTree {
    entries: Vec<CapturedEntry>,
    excluded: Vec<ExcludedEntry>,
  },
  External,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotManifest {
  pub version: u32,
  pub head_commit: Option<String>,
  pub baseline: Option<Baseline>,
  pub captured: Vec<CapturedEntry>,
  pub excluded: Vec<ExcludedEntry>,
}

pub(crate) fn is_safe_relative_path(path: &str) -> bool {
  !path.is_empty()
    && !path.contains('\\')
    && Path::new(path)
      .components()
      .all(|component| matches!(component, Component::Normal(_)))
}

pub(crate) fn symlink_target_stays_inside(entry_path: &str, target: &str) -> bool {
  if target.is_empty() || target.starts_with('/') || target.contains(':') || target.contains('\\') {
    return false;
  }
  let base_dir = entry_path.rsplit_once('/').map_or("", |(parent, _)| parent);
  let mut depth: i64 = 0;
  base_dir
    .split('/')
    .chain(target.split('/'))
    .filter(|segment| !segment.is_empty())
    .all(|segment| match segment {
      ".." => {
        depth -= 1;
        depth >= 0
      }
      "." => true,
      _ => {
        depth += 1;
        true
      }
    })
}
