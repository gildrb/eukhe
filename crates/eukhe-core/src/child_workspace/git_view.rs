use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::Context as _;

use crate::workspace_snapshot::git::git_command;

/// The base commit's object, after its `tree` line.
const BASE_COMMIT: &str = "author eukhe <eukhe@localhost> 0 +0000\n\
                           committer eukhe <eukhe@localhost> 0 +0000\n\
                           \n\
                           The workspace at the child's start\n";

/// No automatic garbage collection or maintenance: a background run
/// would outlive the build of the repository and its rename.
const NO_UPKEEP: [&str; 4] = ["-c", "gc.auto=0", "-c", "maintenance.auto=false"];

/// What asking for the view found or did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitView {
  /// The copy is a repository already.
  Present,
  /// The copy became a repository with the base commit.
  Made,
  /// No `git` program to run: the copy stays without a view.
  NoGit,
}

/// Only a missing git executable is optional. Filesystem failures while
/// building the view (including a missing staging directory) propagate.
enum BuildError {
  NoGit,
  Failed(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for BuildError {
  fn from(error: E) -> Self {
    Self::Failed(error.into())
  }
}

/// Make `tree` (the child's copy) a repository whose index and commit
/// are `base`, built beside them under `root` and renamed into `tree` in
/// one step; a repository already in `tree` stays.
///
/// # Errors
///
/// A git step cannot start (other than a missing `git`) or fails, or the
/// repository cannot be renamed into place.
#[tracing::instrument(level = "debug")]
pub(super) async fn make(root: &Path, base: &Path, tree: &Path) -> anyhow::Result<GitView> {
  let tree = tokio::fs::canonicalize(tree).await?;
  let target = tree.join(".git");
  if tokio::fs::symlink_metadata(&target).await.is_ok() {
    return Ok(GitView::Present);
  }
  let staging = root.join(format!("git.staging-{}", uuid::Uuid::new_v4().simple()));
  let view = match build(&staging, base).await {
    Ok(git_dir) => match tokio::fs::rename(&git_dir, &target).await {
      Ok(()) => configure_excludes(&target, &tree)
        .await
        .map(|()| GitView::Made),
      // Another git step of the child made it first.
      Err(_) if tokio::fs::symlink_metadata(&target).await.is_ok() => Ok(GitView::Present),
      Err(error) => Err(error.into()),
    },
    Err(BuildError::NoGit) => Ok(GitView::NoGit),
    Err(BuildError::Failed(error)) => Err(error),
  };
  if let Err(error) = super::files::if_present(tokio::fs::remove_dir_all(&staging).await) {
    tracing::warn!(%error, staging = %staging.display(), "cannot remove a git staging dir");
  }
  view
}

/// Keep the child's `.jj` workspace metadata out of its git view even
/// when a script rewrites `.git/info/exclude`: the view reads its own
/// excludes file inside the git directory.
async fn configure_excludes(target: &Path, tree: &Path) -> anyhow::Result<()> {
  let exclude = target.join("eukhe-exclude");
  let exclude_arg = exclude
    .to_str()
    .with_context(|| format!("{} is not UTF-8", exclude.display()))?;
  let at = format!("--git-dir={}", target.display());
  match git(
    &[at.as_str(), "config", "core.excludesFile", exclude_arg],
    tree,
  )
  .await
  {
    Ok(_) => Ok(()),
    Err(BuildError::Failed(error)) => Err(error),
    Err(BuildError::NoGit) => Err(anyhow::anyhow!(
      "git did not run to configure the git view in {}",
      tree.display()
    )),
  }
}

/// Build the repository in `staging`: an empty one, the base added to
/// its index, the base commit as `HEAD`. Return its git directory.
async fn build(staging: &Path, base: &Path) -> Result<PathBuf, BuildError> {
  let git_dir = staging.join(".git");
  let commit = staging.join("base-commit");
  let [staging_arg, git_dir_arg, base_arg, commit_arg] =
    [staging, git_dir.as_path(), base, commit.as_path()].map(|path| {
      path
        .to_str()
        .with_context(|| format!("{} is not UTF-8", path.display()))
    });
  let (at, work_tree) = (
    format!("--git-dir={}", git_dir_arg?),
    format!("--work-tree={}", base_arg?),
  );
  git(&["init", "--quiet", "--template=", staging_arg?], base).await?;
  // The seed is a jj workspace: its `.jj` is metadata, never part of the
  // child's base.
  let info = git_dir.join("info");
  tokio::fs::create_dir_all(&info).await?;
  tokio::fs::write(info.join("exclude"), ".jj/\n").await?;
  tokio::fs::write(git_dir.join("eukhe-exclude"), ".jj/\n").await?;
  git(&[at.as_str(), work_tree.as_str(), "add", "--all"], base).await?;
  let tree_id = git(&[at.as_str(), "write-tree"], base).await?;
  tokio::fs::write(&commit, format!("tree {tree_id}\n{BASE_COMMIT}")).await?;
  let hash = [
    at.as_str(),
    "hash-object",
    "-t",
    "commit",
    "-w",
    commit_arg?,
  ];
  let commit_id = git(&hash, base).await?;
  git(&[at.as_str(), "update-ref", "HEAD", &commit_id], base).await?;
  Ok(git_dir)
}

/// Run `git args` in `cwd`, without automatic upkeep.
async fn git(args: &[&str], cwd: &Path) -> Result<String, BuildError> {
  let args: Vec<&str> = NO_UPKEEP.iter().chain(args).copied().collect();
  let output = git_command(&args, cwd).stdin(Stdio::null()).output().await;
  let Some(output) = super::files::if_present(output)? else {
    return Err(::core::convert::Into::into(BuildError::NoGit));
  };
  if !output.status.success() {
    return Err(
      anyhow::anyhow!(
        "git {} in {}: {}",
        args.join(" "),
        cwd.display(),
        String::from_utf8_lossy(&output.stderr).trim()
      )
      .into(),
    );
  }
  Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}
