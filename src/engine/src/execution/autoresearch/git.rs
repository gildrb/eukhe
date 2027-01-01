use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use anyhow::{bail, Context as _};
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

use crate::storage::workspace_snapshot::{git::read_pipe_capped, SnapshotLimits};

pub(crate) const BRANCH_PREFIX: &str = "autoresearch/";

const SLUG_MAX: usize = 32;

const SLUG_WORDS: usize = 4;

const FILLER_WORDS: &[&str] = &[
  "a", "an", "and", "are", "as", "at", "be", "by", "for", "from", "in", "into", "is", "it", "its",
  "my", "of", "on", "or", "our", "please", "so", "that", "the", "this", "to", "with", "your",
];

const DIRTY_PREVIEW: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Repo {
  pub(crate) root: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Workspace {
  pub(crate) root: PathBuf,
  pub(crate) repo: Option<Repo>,
  pub(crate) branch: Option<String>,
}

impl Workspace {
  /// # Errors
  pub(crate) async fn of(cwd: &Path) -> anyhow::Result<Self> {
    let top = git_in(cwd, &["rev-parse", "--show-toplevel"]).await;
    let Some(top) = top.ok().filter(|out| out.status.success()) else {
      anyhow::ensure!(
        !cwd
          .ancestors()
          .any(|dir| dir.join(".git").symlink_metadata().is_ok()),
        "could not identify the repository; refusing autoresearch"
      );
      return Ok(Self {
        root: cwd.to_path_buf(),
        repo: None,
        branch: None,
      });
    };
    let repo = Repo {
      root: PathBuf::from(String::from_utf8_lossy(&top.stdout).trim()),
    };
    let branch = repo.branch().await?;
    Ok(Self {
      root: repo.root.clone(),
      repo: Some(repo),
      branch,
    })
  }

  pub(crate) fn on_autoresearch_branch(&self) -> bool {
    self
      .branch
      .as_deref()
      .is_some_and(|branch| branch.starts_with(BRANCH_PREFIX))
  }

  pub(super) async fn protected(&self) -> anyhow::Result<bool> {
    let Some(repo) = &self.repo else {
      return Ok(false);
    };
    anyhow::ensure!(
      repo.branch().await? == self.branch,
      "branch changed during autoresearch"
    );
    match self.branch.as_deref() {
      Some(branch) => repo.protects(branch).await,
      None => Ok(false),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Branch {
  Kept(String),
  Created(String),
  NoGit,
}

impl Branch {
  pub(crate) fn line(&self) -> String {
    match self {
      Self::Kept(name) => format!("Using the autoresearch branch `{name}`."),
      Self::Created(name) => format!("Created and checked out the branch `{name}`."),
      Self::NoGit => "Not in a git repository: autoresearch runs without a branch, \
commits of kept runs, or resets of the others."
        .to_owned(),
    }
  }
}

/// # Errors
pub(crate) async fn ensure_branch(
  workspace: &Workspace,
  goal: Option<&str>,
  date: &str,
) -> anyhow::Result<Branch> {
  let Some(repo) = &workspace.repo else {
    return Ok(Branch::NoGit);
  };
  let protected = workspace.protected().await?;
  if let Some(branch) = workspace
    .branch
    .as_deref()
    .filter(|_| protected || workspace.on_autoresearch_branch())
  {
    return Ok(Branch::Kept(branch.to_owned()));
  }
  let dirty = repo.dirty_paths().await?;
  if !dirty.is_empty() {
    let mut preview = dirty
      .iter()
      .take(DIRTY_PREVIEW)
      .map(String::as_str)
      .collect::<Vec<_>>()
      .join(", ");
    if dirty.len() > DIRTY_PREVIEW {
      preview = format!("{preview} (+{} more)", dirty.len() - DIRTY_PREVIEW);
    }
    bail!(
      "the work tree has changes ({preview}). Commit or stash them before autoresearch \
starts: a new autoresearch/* branch needs a clean baseline. To keep a harness you wrote \
already, create the branch yourself (`git switch -c autoresearch/<name>`): autoresearch keeps it."
    );
  }
  let slug = slug(goal.unwrap_or_default());
  let slug = if slug.is_empty() { "session" } else { &slug };
  let base = format!("{BRANCH_PREFIX}{slug}-{date}");
  let mut name = base.clone();
  let mut suffix = 2;
  while repo.branch_exists(&name).await? {
    name = format!("{base}-{suffix}");
    suffix += 1;
  }
  repo.run(&["checkout", "-q", "-b", &name]).await?;
  Ok(Branch::Created(name))
}

pub(crate) fn slug(goal: &str) -> String {
  let folded: String = goal
    .nfkd()
    .filter(|character| !is_combining_mark(*character))
    .collect();
  let words: Vec<String> = folded
    .split(|character: char| !character.is_ascii_alphanumeric())
    .filter(|word| !word.is_empty())
    .map(str::to_ascii_lowercase)
    .collect();
  let content: Vec<&str> = words
    .iter()
    .map(String::as_str)
    .filter(|word| !FILLER_WORDS.contains(word))
    .collect();
  let chosen: Vec<&str> = if content.is_empty() {
    words.iter().map(String::as_str).collect()
  } else {
    content
  };
  let mut out = String::new();
  for word in chosen.into_iter().take(SLUG_WORDS) {
    if out.is_empty() {
      out.push_str(&word[..word.len().min(SLUG_MAX)]);
    } else if out.len() + 1 + word.len() <= SLUG_MAX {
      out.push('-');
      out.push_str(word);
    } else {
      break;
    }
  }
  out
}

impl Repo {
  async fn branch(&self) -> anyhow::Result<Option<String>> {
    let out = git_in(&self.root, &["symbolic-ref", "--quiet", "HEAD"]).await?;
    if out.status.code() == Some(1) {
      return Ok(None);
    }
    anyhow::ensure!(out.status.success(), "could not read HEAD");
    Ok(Some(
      std::str::from_utf8(&out.stdout)?
        .trim_end_matches('\n')
        .strip_prefix("refs/heads/")
        .context("HEAD does not name a local branch")?
        .to_owned(),
    ))
  }

  async fn protects(&self, name: &str) -> anyhow::Result<bool> {
    let keys = self
      .run(&[
        "config",
        "--local",
        "--no-includes",
        "-z",
        "--name-only",
        "--list",
      ])
      .await?;
    if name.starts_with("autoresearch/erasure-") {
      return Ok(true);
    }
    if !keys
      .stdout
      .split(|byte| *byte == 0)
      .any(|key| key == b"erasure.protectbranch")
    {
      return Ok(false);
    }
    let out = self
      .run(&[
        "config",
        "--local",
        "--no-includes",
        "-z",
        "--get-all",
        "erasure.protectBranch",
      ])
      .await?;
    Ok(
      out
        .stdout
        .split(|byte| *byte == 0)
        .any(|branch| branch == name.as_bytes()),
    )
  }

  async fn branch_exists(&self, name: &str) -> anyhow::Result<bool> {
    let reference = format!("refs/heads/{name}");
    let out = git_in(
      &self.root,
      &["show-ref", "--verify", "--quiet", reference.as_str()],
    )
    .await?;
    Ok(out.status.success())
  }

  pub(crate) async fn dirty_paths(&self) -> anyhow::Result<Vec<String>> {
    let out = self
      .run(&["status", "--porcelain=v1", "-z", "--untracked-files=all"])
      .await?;
    parse_status(&String::from_utf8_lossy(&out.stdout))
  }

  pub(super) async fn protected_dirty_paths(&self) -> anyhow::Result<Vec<String>> {
    let out = capture(unfiltered_command(&self.root).await?.args([
      "status",
      "--porcelain=v1",
      "-z",
      "--untracked-files=all",
    ]))
    .await?;
    anyhow::ensure!(
      out.status.success(),
      "could not read protected work tree status"
    );
    parse_status(std::str::from_utf8(&out.stdout)?)
  }

  /// # Errors
  pub(crate) async fn commit_all(&self, message: &str) -> anyhow::Result<String> {
    self.run(&["add", "-A"]).await?;
    let staged = git_in(&self.root, &["diff", "--cached", "--quiet"]).await?;
    if staged.status.success() {
      return Ok("nothing to commit".to_owned());
    }
    self.run(&["commit", "-q", "-m", message]).await?;
    let head = self.run(&["rev-parse", "--short=12", "HEAD"]).await?;
    Ok(format!(
      "committed {}",
      String::from_utf8_lossy(&head.stdout).trim()
    ))
  }

  /// # Errors
  pub(crate) async fn reset(&self) -> anyhow::Result<String> {
    self.run(&["reset", "-q", "--hard", "HEAD"]).await?;
    self.run(&["clean", "-q", "-fd"]).await?;
    Ok("work tree reset to HEAD".to_owned())
  }

  async fn run(&self, args: &[&str]) -> anyhow::Result<Output> {
    let out = git_in(&self.root, args).await?;
    if !out.status.success() {
      bail!(
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr).trim()
      );
    }
    Ok(out)
  }
}

fn parse_status(listing: &str) -> anyhow::Result<Vec<String>> {
  let limit = SnapshotLimits::default().max_baseline_entries;
  let mut seen = HashSet::new();
  let mut paths = Vec::new();
  let mut fields = listing.split('\0');
  while let Some(entry) = fields.next() {
    if entry.len() < 4 {
      continue;
    }
    let (code, path) = entry.split_at(3);
    let source = if code.starts_with(['R', 'C']) {
      fields.next()
    } else {
      None
    };
    for path in std::iter::once(path).chain(source) {
      if !path.is_empty() && seen.insert(path) {
        anyhow::ensure!(paths.len() < limit, "Git status exceeds {limit} paths");
        paths.push(path.to_owned());
      }
    }
  }
  Ok(paths)
}

fn normalize(spec: &str) -> String {
  let spec = spec.trim().replace('\\', "/");
  let spec = spec.trim_start_matches("./").trim_end_matches('/');
  if spec.is_empty() {
    ".".to_owned()
  } else {
    spec.to_owned()
  }
}

fn within(path: &str, spec: &str) -> bool {
  let spec = normalize(spec);
  let path = normalize(path);
  spec == "."
    || path == spec
    || path
      .strip_prefix(spec.as_str())
      .is_some_and(|rest| rest.starts_with('/'))
}

pub(crate) fn deviations(
  changed: &[String],
  scope: &[String],
  off_limits: &[String],
) -> Vec<String> {
  changed
    .iter()
    .filter(|path| {
      off_limits.iter().any(|spec| within(path, spec))
        || (!scope.is_empty() && !scope.iter().any(|spec| within(path, spec)))
    })
    .cloned()
    .collect()
}

async fn git_in(dir: &Path, args: &[&str]) -> anyhow::Result<Output> {
  capture(git_command(dir).args(args))
    .await
    .with_context(|| format!("could not run git {}", args.join(" ")))
}

pub(super) async fn capture(command: &mut tokio::process::Command) -> anyhow::Result<Output> {
  let mut child = command
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()?;
  let stdout = read_pipe_capped(child.stdout.take(), 16 << 20);
  let stderr = read_pipe_capped(child.stderr.take(), 64 << 10);
  let (status, (stdout, out_cut), (stderr, err_cut)) = tokio::join!(child.wait(), stdout, stderr);
  anyhow::ensure!(
    !out_cut && !err_cut,
    "incomplete autoresearch command output"
  );
  Ok(Output {
    status: status?,
    stdout,
    stderr,
  })
}

pub(super) fn git_command(dir: &Path) -> tokio::process::Command {
  let mut command = tokio::process::Command::new("git");
  command
    .args(eukhe_shell::GIT_UNTRUSTED_REPO_ARGS)
    .arg("-C")
    .arg(dir)
    .env("GIT_OPTIONAL_LOCKS", "0")
    .stdin(std::process::Stdio::null())
    .kill_on_drop(true);
  command
}

pub(super) async fn unfiltered_command(root: &Path) -> anyhow::Result<tokio::process::Command> {
  let filters = git_in(
    root,
    &[
      "config",
      "-z",
      "--name-only",
      "--get-regexp",
      "^filter\\..*\\.(clean|process)$",
    ],
  )
  .await?;
  anyhow::ensure!(
    filters.status.success() || (filters.status.code() == Some(1) && filters.stderr.is_empty()),
    "could not inspect Git filters"
  );
  let mut command = git_command(root);
  for key in std::str::from_utf8(&filters.stdout)?.split_terminator('\0') {
    command.args(["-c", &format!("{key}=")]);
  }
  Ok(command)
}

#[cfg(test)]
#[path = "git_tests.rs"]
mod tests;
