use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::sync::mpsc;

/// How often the background probe re-reads the placement (a branch switch
/// shows within this window).
const REFRESH: Duration = Duration::from_secs(2);

/// The cwd's git placement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitPlacement {
  /// The checked-out branch, or the short commit id of a detached HEAD.
  pub branch: Option<String>,
  /// Set when the cwd is inside a linked worktree.
  pub worktree: Option<LinkedWorktree>,
}

/// A linked worktree (`git worktree add`): the primary checkout's
/// directory name and the worktree's own directory name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedWorktree {
  pub project: String,
  pub name: String,
}

/// Probe the placement of `cwd`: the nearest ancestor holding `.git`.
/// `None` outside a repository or when the git files are unreadable.
#[must_use]
pub fn probe(cwd: &Path) -> Option<GitPlacement> {
  let root = cwd.ancestors().find(|dir| dir.join(".git").exists())?;
  let dot_git = root.join(".git");
  if dot_git.is_dir() {
    return Some(GitPlacement {
      branch: read_branch(&dot_git),
      worktree: None,
    });
  }
  // A `.git` file points at the real git dir: a linked worktree (its
  // git dir names the shared one in `commondir`) or a submodule.
  let pointer = std::fs::read_to_string(&dot_git).ok()?;
  let git_dir = root.join(pointer.strip_prefix("gitdir:")?.trim());
  Some(GitPlacement {
    branch: read_branch(&git_dir),
    worktree: linked_worktree(root, &git_dir),
  })
}

/// The project and worktree names of a linked worktree rooted at `root`.
fn linked_worktree(root: &Path, git_dir: &Path) -> Option<LinkedWorktree> {
  let common = std::fs::read_to_string(git_dir.join("commondir")).ok()?;
  let common = git_dir.join(common.trim());
  let common = std::fs::canonicalize(&common).unwrap_or(common);
  let primary = if common.file_name().is_some_and(|name| name == ".git") {
    common.parent()?
  } else {
    common.as_path()
  };
  let project = primary.file_name()?.to_string_lossy();
  let project = project.strip_suffix(".git").unwrap_or(&project);
  Some(LinkedWorktree {
    project: project.to_string(),
    name: root.file_name()?.to_string_lossy().into_owned(),
  })
}

/// The branch `HEAD` names, or the short id of a detached `HEAD`.
fn read_branch(git_dir: &Path) -> Option<String> {
  let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
  let head = head.trim();
  if let Some(reference) = head.strip_prefix("ref: ") {
    Some(
      reference
        .strip_prefix("refs/heads/")
        .unwrap_or(reference)
        .to_string(),
    )
  } else {
    head.get(..7).map(str::to_string)
  }
}

/// Watch the placement of `cwd` on a background task: every change
/// (the first probe included, when it finds a repository) arrives on the
/// returned channel. The task ends when the receiver drops.
pub(crate) fn watch(cwd: PathBuf) -> mpsc::UnboundedReceiver<Option<GitPlacement>> {
  let (tx, rx) = mpsc::unbounded_channel();
  tokio::spawn(async move {
    let mut last: Option<GitPlacement> = None;
    loop {
      let dir = cwd.clone();
      let Ok(placement) = tokio::task::spawn_blocking(move || probe(&dir)).await else {
        return;
      };
      if placement != last {
        if tx.send(placement.clone()).is_err() {
          return;
        }
        last = placement;
      }
      tokio::select! {
          () = tokio::time::sleep(REFRESH) => {}
          () = tx.closed() => return,
      }
    }
  });
  rx
}

#[cfg(test)]
#[path = "git_placement_tests.rs"]
mod tests;
