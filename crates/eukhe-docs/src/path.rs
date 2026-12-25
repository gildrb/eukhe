use std::path::{Component, Path, PathBuf};

/// Resolve an authored path: `~` expands to `home`, relative paths join `cwd`.
#[must_use]
pub fn resolve(cwd: &Path, home: Option<&Path>, authored: &str) -> PathBuf {
  let expanded = if let (Some(rest), Some(home)) = (authored.strip_prefix('~'), home) {
    if rest.is_empty() {
      home.to_path_buf()
    } else if let Some(rest) = rest.strip_prefix('/') {
      home.join(rest)
    } else {
      PathBuf::from(authored)
    }
  } else {
    PathBuf::from(authored)
  };
  if expanded.is_absolute() {
    expanded
  } else {
    cwd.join(expanded)
  }
}

/// Drop `.` components and resolve `..` against the preceding component,
/// without touching the filesystem. This is filesystem semantics, not
/// confinement: `..` at `/` stays at `/` (POSIX `/..` is `/`), and a
/// relative path's leading `..` is dropped (callers join onto a root first,
/// as node `path.resolve` does). Internal URLs never come here: their paths
/// go through [`crate::Url::names`], which rejects a `..` above the root.
#[must_use]
pub fn lexical_normalize(path: &Path) -> PathBuf {
  let mut normalized = PathBuf::new();
  for component in path.components() {
    match component {
      Component::CurDir => {}
      Component::ParentDir => {
        normalized.pop();
      }
      Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
        normalized.push(component.as_os_str());
      }
    }
  }
  normalized
}

#[cfg(test)]
#[path = "path_tests.rs"]
mod tests;
