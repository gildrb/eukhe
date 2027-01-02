use std::io;
use std::path::Path;

use tempfile::TempDir;

use super::super::workspace::{git, git_toplevel};
use crate::orchestration::child_workspace::clone_file;

const DEPENDENCY_DIRS: &[&str] = &["node_modules", ".venv", "venv"];
const SKIPPED_DIRS: &[&str] = &[".git", "target", "__pycache__"];

#[derive(Debug)]
pub(crate) struct Scratch {
  root: TempDir,
}

impl Scratch {
  fn new() -> io::Result<Self> {
    let root = tempfile::Builder::new()
      .prefix("eukhe-strength-")
      .tempdir()?;
    Ok(Self { root })
  }

  pub(crate) fn root(&self) -> &Path {
    self.root.path()
  }

  pub(super) fn fresh(&self) -> io::Result<Self> {
    let scratch = Self::new()?;
    copy_tree(self.root(), scratch.root(), &["__pycache__"])?;
    Ok(scratch)
  }
}

/// # Errors
pub(crate) fn copy(workspace: &Path) -> io::Result<Scratch> {
  let scratch = Scratch::new()?;
  if git_toplevel(workspace)?.is_some() {
    let listed = git(workspace, &["ls-files", "-co", "--exclude-standard", "-z"])?;
    for path in listed
      .split(|byte| *byte == 0)
      .filter(|path| !path.is_empty())
    {
      let relative = Path::new(std::str::from_utf8(path).map_err(io::Error::other)?);
      if relative
        .parent()
        .is_some_and(|parent| DEPENDENCY_DIRS.iter().any(|dir| parent.starts_with(dir)))
      {
        continue;
      }
      copy_entry(&workspace.join(relative), &scratch.root().join(relative))?;
    }
    for dir in DEPENDENCY_DIRS {
      let source = workspace.join(dir);
      let target = scratch.root().join(dir);
      if eukhe_platform::fs::missing(source.metadata())?.is_some_and(|meta| meta.is_dir())
        && eukhe_platform::fs::missing(target.symlink_metadata())?.is_none()
      {
        copy_tree(&source, &target, &[])?;
      }
    }
  } else {
    copy_tree(workspace, scratch.root(), SKIPPED_DIRS)?;
  }
  Ok(scratch)
}

fn copy_entry(source: &Path, target: &Path) -> io::Result<()> {
  let Some(meta) = eukhe_platform::fs::missing(std::fs::symlink_metadata(source))? else {
    return Ok(());
  };
  if let Some(parent) = target.parent() {
    std::fs::create_dir_all(parent)?;
  }
  if meta.file_type().is_symlink() {
    let link = std::fs::read_link(source)?;
    return symlink(&link, target);
  }
  if meta.is_dir() {
    return copy_tree(source, target, SKIPPED_DIRS);
  }
  if !meta.is_file() {
    return Err(io::Error::other(format!(
      "{} is not a regular file",
      source.display()
    )));
  }
  copy_file(source, target, &meta)
}

fn copy_file(source: &Path, target: &Path, meta: &std::fs::Metadata) -> io::Result<()> {
  clone_file(source, target, meta).or_else(|_| std::fs::copy(source, target).map(drop))
}

fn copy_tree(source: &Path, target: &Path, skipped: &[&str]) -> io::Result<()> {
  std::fs::create_dir_all(target)?;
  for entry in std::fs::read_dir(source)? {
    let entry = entry?;
    let name = entry.file_name();
    if skipped.iter().any(|skip| name == *skip) {
      continue;
    }
    let from = entry.path();
    let to = target.join(&name);
    let kind = entry.file_type()?;
    if kind.is_symlink() {
      symlink(&std::fs::read_link(&from)?, &to)?;
    } else if kind.is_dir() {
      copy_tree(&from, &to, skipped)?;
    } else if kind.is_file() {
      copy_file(&from, &to, &entry.metadata()?)?;
    } else {
      return Err(io::Error::other(format!(
        "{} is not a regular file",
        from.display()
      )));
    }
  }
  Ok(())
}

#[cfg(unix)]
fn symlink(link: &Path, at: &Path) -> io::Result<()> {
  std::os::unix::fs::symlink(link, at)
}

#[cfg(windows)]
fn symlink(link: &Path, at: &Path) -> io::Result<()> {
  std::os::windows::fs::symlink_file(link, at)
}

#[cfg(test)]
#[path = "scratch_tests.rs"]
mod tests;
