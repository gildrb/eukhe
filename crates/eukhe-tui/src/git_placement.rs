use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::sync::mpsc;

const REFRESH: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitPlacement {
  pub branch: Option<String>,
  pub worktree: Option<LinkedWorktree>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedWorktree {
  pub project: String,
  pub name: String,
}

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
  let pointer = std::fs::read_to_string(&dot_git).ok()?;
  let git_dir = root.join(pointer.strip_prefix("gitdir:")?.trim());
  Some(GitPlacement {
    branch: read_branch(&git_dir),
    worktree: linked_worktree(root, &git_dir),
  })
}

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

fn read_branch(git_dir: &Path) -> Option<String> {
  let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
  let head = head.trim();
  match head.strip_prefix("ref: ") {
    Some(reference) => Some(
      reference
        .strip_prefix("refs/heads/")
        .unwrap_or(reference)
        .to_string(),
    ),
    None => head.get(..7).map(str::to_string),
  }
}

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
mod tests {
  use super::*;

  fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    std::fs::write(path, text).expect("write");
  }

  #[test]
  fn a_checkout_reports_its_branch_from_any_subdirectory() {
    let temp = tempfile::tempdir().expect("tempdir");
    let repo = temp.path().join("proj");
    write(&repo.join(".git/HEAD"), "ref: refs/heads/main\n");
    let nested = repo.join("src/deep");
    std::fs::create_dir_all(&nested).expect("mkdir");
    assert_eq!(
      probe(&nested),
      Some(GitPlacement {
        branch: Some("main".to_string()),
        worktree: None,
      })
    );
  }

  #[test]
  fn a_detached_head_reports_the_short_commit_id() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(
      &temp.path().join(".git/HEAD"),
      "0123456789abcdef0123456789abcdef01234567\n",
    );
    assert_eq!(
      probe(temp.path()),
      Some(GitPlacement {
        branch: Some("0123456".to_string()),
        worktree: None,
      })
    );
  }

  #[test]
  fn a_linked_worktree_names_its_project_and_itself() {
    let temp = tempfile::tempdir().expect("tempdir");
    let common = temp.path().join("eukhe/.git");
    let git_dir = common.join("worktrees/eukhe-CLI");
    write(&common.join("HEAD"), "ref: refs/heads/main\n");
    write(&git_dir.join("HEAD"), "ref: refs/heads/CLI\n");
    write(&git_dir.join("commondir"), "../..\n");
    let worktree = temp.path().join("eukhe-CLI");
    write(
      &worktree.join(".git"),
      &format!("gitdir: {}\n", git_dir.display()),
    );
    assert_eq!(
      probe(&worktree),
      Some(GitPlacement {
        branch: Some("CLI".to_string()),
        worktree: Some(LinkedWorktree {
          project: "eukhe".to_string(),
          name: "eukhe-CLI".to_string(),
        }),
      })
    );
  }

  #[test]
  fn a_directory_outside_any_repository_has_no_placement() {
    let temp = tempfile::tempdir().expect("tempdir");
    assert_eq!(probe(temp.path()), None);
  }
}
