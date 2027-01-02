use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{ensure, Context as _};
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use super::git::{capture, git_command, unfiltered_command, Workspace};
use super::runner::{self, Harness, HARNESSES};

pub(super) const FROZEN: &str = "tools/research/frozen";

pub(super) fn frozen_paths(manifest: &str) -> anyhow::Result<Vec<&str>> {
  let mut paths = Vec::from(HARNESSES.map(|harness| harness.path));
  paths.push("tools/research");
  for path in manifest.lines().filter(|line| !line.is_empty()) {
    ensure!(
      !path.trim().is_empty()
        && !path.contains(['\\', '\0', ':', '*', '?', '[', ']', '{', '}'])
        && path.split('/').all(|part| !matches!(part, "" | "." | "..")
          && !part.eq_ignore_ascii_case(".git")
          && !part.eq_ignore_ascii_case(".jj")),
      "invalid frozen benchmark path: {path}"
    );
    paths.push(path);
  }
  Ok(paths)
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct Measured {
  branch: String,
  parent: String,
  base: String,
  tree: String,
}

pub(super) struct Prepared {
  pub(super) branch: String,
  pub(super) parent: String,
  pub(super) tree: String,
  pub(super) commit: String,
  pub(super) index: PathBuf,
  pub(super) lock: tempfile::NamedTempFile,
}

async fn checked(command: &mut Command) -> anyhow::Result<String> {
  let out = capture(command).await?;
  ensure!(
    out.status.success(),
    "git failed: {}",
    String::from_utf8_lossy(&out.stderr).trim()
  );
  Ok(
    String::from_utf8(out.stdout)?
      .trim_end_matches('\n')
      .to_owned(),
  )
}

async fn require_evaluator(
  root: &Path,
  base: &str,
  tree: &str,
  index: Option<&Path>,
) -> anyhow::Result<()> {
  ensure!(
    !base.is_empty() && base.bytes().all(|byte| byte.is_ascii_hexdigit()),
    "invalid protected benchmark tree"
  );
  let entry = checked(git_command(root).args(["ls-tree", base, "--", FROZEN])).await?;
  let manifest = if entry.is_empty() {
    String::new()
  } else {
    ensure!(
      entry.starts_with("100644 blob ") || entry.starts_with("100755 blob "),
      "expected a regular frozen benchmark manifest"
    );
    checked(git_command(root).args(["cat-file", "blob", &format!("{base}:{FROZEN}")])).await?
  };
  let paths = frozen_paths(&manifest)?;
  let changed = checked(
    git_command(root)
      .args([
        "diff-tree",
        "-r",
        "--no-ext-diff",
        "--no-textconv",
        "--name-only",
        base,
        tree,
        "--",
      ])
      .args(&paths),
  )
  .await?;
  ensure!(
    changed.is_empty(),
    "protected runs require the committed benchmark harness: {changed}"
  );
  if let Some(index) = index {
    let extra = checked(
      git_command(root)
        .env("GIT_INDEX_FILE", index)
        .args([
          "ls-files",
          "--others",
          "--exclude=**/__pycache__/*.pyc",
          "--",
        ])
        .args(paths),
    )
    .await?;
    ensure!(
      extra.is_empty(),
      "untracked input shadows the committed benchmark harness: {extra}"
    );
  }
  Ok(())
}

impl Measured {
  pub(super) async fn capture(ws: &Workspace, harness: Option<Harness>) -> anyhow::Result<Self> {
    let root = &ws.root;
    let branch = checked(git_command(root).args(["symbolic-ref", "HEAD"])).await?;
    ensure!(
      branch.strip_prefix("refs/heads/") == ws.branch.as_deref(),
      "branch changed during erasure run"
    );
    let parent =
      checked(git_command(root).args(["rev-parse", "--verify", "HEAD^{commit}"])).await?;
    let base =
      checked(git_command(root).args(["rev-parse", &format!("{parent}^{{tree}}")])).await?;
    // An ignored root script could otherwise shadow the tracked benchmark without a tree diff.
    if let Some(harness) = harness {
      let entry = checked(git_command(root).args(["ls-tree", &base, "--", harness.path])).await?;
      ensure!(
        entry.starts_with("100644 blob ") || entry.starts_with("100755 blob "),
        "protected runs require the committed benchmark harness"
      );
    }
    let scratch = tempfile::tempdir()?;
    let index = scratch.path().join("index");
    let indexed = || {
      let mut command = git_command(root);
      command.env("GIT_INDEX_FILE", &index);
      command
    };
    checked(indexed().args(["read-tree", &base])).await?;
    let mut add = unfiltered_command(root).await?;
    checked(
      add
        .env("GIT_INDEX_FILE", &index)
        .args(["add", "-A", "--", "."]),
    )
    .await?;
    let tree = checked(indexed().arg("write-tree")).await?;
    require_evaluator(root, &base, &tree, Some(&index)).await?;
    Ok(Self {
      branch,
      parent,
      base,
      tree,
    })
  }

  pub(super) fn workload_seed(&self, segment: u32) -> String {
    format!("{}:{segment}", self.branch)
  }

  pub(super) async fn compare(&self, ws: &Workspace, baseline: &Self) -> anyhow::Result<()> {
    ensure!(
      self.branch == baseline.branch,
      "protected baseline branch changed"
    );
    if self.base != baseline.tree {
      require_evaluator(&ws.root, &baseline.tree, &self.base, None).await?;
    }
    Ok(())
  }

  pub(super) async fn require_baseline(&self, ws: &Workspace) -> anyhow::Result<()> {
    ensure!(
      self.base == self.tree,
      "a protected baseline must measure clean HEAD"
    );
    checked(git_command(&ws.root).args(["diff-index", "--cached", "--quiet", &self.base, "--"]))
      .await
      .context("a protected baseline requires a clean index")?;
    Ok(())
  }

  pub(super) async fn unchanged(&self, ws: &Workspace) -> anyhow::Result<()> {
    ensure!(
      *self == Self::capture(ws, runner::discover(&ws.root)).await?,
      "erasure run is stale: branch, baseline or measured tree changed"
    );
    Ok(())
  }

  pub(super) async fn prepare(
    &self,
    ws: &Workspace,
    script: Option<&Path>,
    baseline: bool,
    message: &str,
  ) -> anyhow::Result<Option<Prepared>> {
    if baseline {
      self.require_baseline(ws).await?;
      self.unchanged(ws).await?;
      return Ok(None);
    }
    ensure!(self.tree != self.base, "no erasure change to verify");
    self.unchanged(ws).await?;
    let root = &ws.root;
    let path = std::env::var_os("PATH").context("missing verifier executable path")?;
    let path = std::env::join_paths(std::env::split_paths(&path).filter_map(|dir| {
      dir
        .is_absolute()
        .then(|| dir.canonicalize().ok())
        .flatten()
        .filter(|dir| !dir.starts_with(root))
    }))?;
    ensure!(
      !path.is_empty(),
      "no trusted executable directories for the erasure verifier"
    );
    let script = script
      .context("missing trusted HOME for the erasure verifier")?
      .canonicalize()
      .context("missing installed erasure verifier")?;
    ensure!(
      !script.starts_with(root),
      "the erasure verifier cannot come from the candidate work tree"
    );
    let output = capture(
      Command::new("python3")
        .env_clear()
        .env("PATH", path)
        .arg("-I")
        .arg(script)
        .args([&self.base, &self.tree])
        .current_dir(root)
        .stdin(Stdio::null())
        .kill_on_drop(true),
    )
    .await
    .context("could not start the erasure verifier")?;
    ensure!(
      output.status.success(),
      "erasure verifier refused: {}{}",
      String::from_utf8_lossy(&output.stdout).trim(),
      String::from_utf8_lossy(&output.stderr).trim()
    );
    let pair = format!("{} {}\n", self.base, self.tree);
    ensure!(
      [b"VERIFIED ".as_slice(), b"REVIEWED "]
        .into_iter()
        .any(|label| output.stdout.strip_prefix(label) == Some(pair.as_bytes())),
      "erasure verifier did not attest the measured tree pair"
    );
    let index = checked(git_command(root).args([
      "rev-parse",
      "--path-format=absolute",
      "--git-path",
      "index",
    ]))
    .await?;
    let index = Path::new(&index);
    let lock = tempfile::Builder::new()
      .prefix(&format!(
        "{}.lock",
        index
          .file_name()
          .context("invalid Git index path")?
          .to_str()
          .context("non-UTF8 Git index path")?
      ))
      .rand_bytes(0)
      .tempfile_in(index.parent().context("missing Git index directory")?)?;
    self.unchanged(ws).await?;
    let scratch = tempfile::tempdir()?;
    let next = scratch.path().join("index");
    fs::copy(index, &next)?;
    checked(git_command(root).env("GIT_INDEX_FILE", &next).args([
      "read-tree",
      "-i",
      "-m",
      &self.base,
      &self.tree,
    ]))
    .await?;
    fs::copy(next, lock.path())?;
    let commit = checked(git_command(root).args([
      "commit-tree",
      &self.tree,
      "-p",
      &self.parent,
      "-m",
      message,
    ]))
    .await?;
    Ok(Some(Prepared {
      branch: self.branch.clone(),
      parent: self.parent.clone(),
      tree: self.tree.clone(),
      commit,
      index: index.to_owned(),
      lock,
    }))
  }
}
