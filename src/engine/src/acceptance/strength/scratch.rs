use std::io;
use std::path::{Path, PathBuf};

use super::super::workspace::{git, git_toplevel};

const DEPENDENCY_DIRS: &[&str] = &["node_modules", ".venv", "venv"];
const SKIPPED_DIRS: &[&str] = &[".git", "target", "__pycache__"];

#[derive(Debug)]
pub(crate) struct Scratch {
  root: PathBuf,
}

impl Scratch {
  pub(crate) fn root(&self) -> &Path {
    &self.root
  }
}

impl Drop for Scratch {
  fn drop(&mut self) {
    drop(std::fs::remove_dir_all(&self.root));
  }
}

/// # Errors
pub(crate) fn copy(workspace: &Path) -> io::Result<Scratch> {
  let root = std::env::temp_dir().join(format!("eukhe-strength-{}", uuid::Uuid::new_v4().simple()));
  std::fs::create_dir_all(&root)?;
  let scratch = Scratch { root };
  if git_toplevel(workspace)?.is_some() {
    let listed = git(workspace, &["ls-files", "-co", "--exclude-standard", "-z"])?;
    for path in listed
      .split(|byte| *byte == 0)
      .filter(|path| !path.is_empty())
    {
      let relative = Path::new(std::str::from_utf8(path).map_err(io::Error::other)?);
      copy_entry(&workspace.join(relative), &scratch.root.join(relative))?;
    }
    for dir in DEPENDENCY_DIRS {
      let source = workspace.join(dir);
      if source.is_dir() {
        copy_tree(&source, &scratch.root.join(dir), &[])?;
      }
    }
  } else {
    copy_tree(workspace, &scratch.root, SKIPPED_DIRS)?;
  }
  Ok(scratch)
}

fn copy_entry(source: &Path, target: &Path) -> io::Result<()> {
  let Ok(meta) = std::fs::symlink_metadata(source) else {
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
  std::fs::copy(source, target).map(drop)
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
      std::fs::copy(&from, &to)?;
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
