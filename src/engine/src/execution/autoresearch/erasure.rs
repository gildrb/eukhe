use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{ensure, Context as _};
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use super::git::{capture, git_command, unfiltered_command, Workspace};
use super::runner::{self, Harness, HARNESSES};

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
    ensure!(
      checked(
        git_command(root)
          .args([
            "diff-tree",
            "-r",
            "--no-ext-diff",
            "--no-textconv",
            "--name-only",
            &base,
            &tree,
            "--",
          ])
          .args(HARNESSES.map(|harness| harness.path)),
      )
      .await?
      .is_empty(),
      "protected runs require the committed benchmark harness"
    );
    Ok(Self {
      branch,
      parent,
      base,
      tree,
    })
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
