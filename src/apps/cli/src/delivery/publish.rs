use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

use super::Action;

const ARCHIVE: &str = "linux-x64.tar";

fn command(program: &str, inputs: &[&str]) -> Command {
  let mut command = Command::new(program);
  command
    .env_clear()
    .env("GIT_TERMINAL_PROMPT", "0")
    .env("GH_PROMPT_DISABLED", "1")
    .stdin(Stdio::null())
    .stdout(Stdio::null());
  for name in ["HOME", "PATH"].into_iter().chain(inputs.iter().copied()) {
    if let Some(value) = std::env::var_os(name) {
      command.env(name, value);
    }
  }
  command
}

fn git(state: &Path) -> Command {
  let mut git = command("git", &["SSH_AUTH_SOCK"]);
  git
    .current_dir(state.join("repository"))
    .args(["--no-replace-objects", "--git-dir=.git"]);
  git
}

fn query(state: &Path, args: &[&str]) -> Result<String> {
  let output = git(state).args(args).stdout(Stdio::piped()).output()?;
  ensure!(output.status.success(), "staging repository query failed");
  let mut value = String::from_utf8(output.stdout)?;
  ensure!(
    value.pop() == Some('\n'),
    "missing staging repository input"
  );
  Ok(value)
}

fn run(command: &mut Command) -> Result<()> {
  let status = command.status()?;
  ensure!(status.success(), "publication command failed: {status}");
  Ok(())
}

fn check_hooks(state: &Path) -> Result<()> {
  let repository = fs::canonicalize(state.join("repository"))?;
  let hooks = query(
    state,
    &["rev-parse", "--path-format=absolute", "--git-path", "hooks"],
  )?;
  let hooks = Path::new(&hooks).canonicalize()?;
  let metadata = repository.join(".git");
  for path in [
    &hooks,
    &hooks.join("pre-push"),
    &hooks.join("reference-transaction"),
  ] {
    if path.try_exists()? {
      let resolved = path.canonicalize()?;
      ensure!(
        !resolved.starts_with(&repository) || resolved.starts_with(&metadata),
        "staging hooks must be independent of the candidate"
      );
    }
  }
  Ok(())
}

fn urls(state: &Path, remote: &str) -> Result<String> {
  let urls = query(state, &["remote", "get-url", "--push", "--all", remote])?;
  ensure!(!urls.is_empty() && !urls.contains('\r'), "invalid push URL");
  Ok(urls)
}

fn push(
  state: &Path,
  plan: &mut Vec<Command>,
  commit: &str,
  destinations: &[String],
  github: Option<&str>,
) -> Result<()> {
  check_hooks(state)?;
  let origins = urls(state, "origin")?;
  let extra = github.filter(|url| !origins.split('\n').any(|origin| origin == *url));
  ensure!(
    origins
      .split('\n')
      .chain(extra)
      .eq(destinations.iter().map(String::as_str)),
    "staging push destinations differ from approval"
  );
  let update = format!("{commit}:refs/heads/main");
  for remote in std::iter::once("origin").chain(extra.map(|_| "github")) {
    let mut command = git(state);
    command.args([
      "push",
      "--no-follow-tags",
      "--recurse-submodules=no",
      remote,
      &update,
    ]);
    plan.push(command);
  }
  Ok(())
}

fn snapshot(state: &Path, sha256: &str) -> Result<TempDir> {
  let source = state.join(ARCHIVE);
  super::trusted_file(&source)?;
  let directory = TempDir::new_in(state)?;
  let copy = directory.path().join(ARCHIVE);
  fs::copy(source, &copy)?;
  let mut digest = Sha256::new();
  io::copy(&mut File::open(copy)?, &mut digest)?;
  ensure!(
    format!("{:x}", digest.finalize()) == sha256,
    "staging archive digest mismatch"
  );
  Ok(directory)
}

fn release(
  state: &Path,
  plan: &mut Vec<Command>,
  commit: &str,
  destinations: &[String],
  repository: &str,
  sha256: &str,
) -> Result<TempDir> {
  let github = urls(state, "github")?;
  let target = [
    "https://github.com/",
    "git@github.com:",
    "ssh://git@github.com/",
  ]
  .iter()
  .find_map(|prefix| github.strip_prefix(prefix))
  .context("invalid GitHub push URL")?;
  ensure!(
    target.strip_suffix(".git").unwrap_or(target) == repository,
    "staging GitHub repository differs from approval"
  );
  let archive = snapshot(state, sha256)?;
  let gh = || {
    let mut cmd = command("gh", &["GH_TOKEN", "GITHUB_TOKEN"]);
    cmd.current_dir(archive.path());
    cmd
  };
  run(gh().arg("--version"))?;
  if !destinations.is_empty() {
    push(state, plan, commit, destinations, Some(&github))?;
  }
  let tag = format!("ci-linux-{commit}-{sha256}");
  let mut create = gh();
  create.args([
    "release",
    "create",
    &tag,
    ARCHIVE,
    "--repo",
    repository,
    "--draft",
    "--target",
    commit,
    "--title",
    &tag,
    "--notes",
    "Linux x64 staging",
  ]);
  plan.push(create);
  let mut dispatch = gh();
  dispatch.args([
    "workflow",
    "run",
    "eukhe-release.yml",
    "--repo",
    repository,
    "--ref",
    "main",
    "-f",
    &format!("sha={commit}"),
    "-f",
    &format!("linux_sha256={sha256}"),
  ]);
  plan.push(dispatch);
  Ok(archive)
}

fn check_commit(state: &Path, commit: &str) -> Result<()> {
  ensure!(
    super::trusted(&state.join("repository"))?.is_dir()
      && super::trusted(&state.join("repository/.git"))?.is_dir(),
    "invalid staging repository"
  );
  ensure!(
    query(state, &["cat-file", "-t", commit])? == "commit",
    "missing staging commit"
  );
  Ok(())
}

pub(super) struct Plan {
  commands: Vec<Command>,
  archive: Option<TempDir>,
}

impl Plan {
  pub(super) fn execute(self) -> Result<()> {
    for mut command in self.commands {
      run(&mut command)?;
    }
    if let Some(archive) = self.archive {
      archive.close()?;
    }
    Ok(())
  }
}

pub(super) fn prepare(state: &Path, action: &Action) -> Result<Plan> {
  let mut commands = Vec::new();
  let archive = match action {
    Action::Push {
      commit,
      destinations,
    } => {
      check_commit(state, commit)?;
      push(state, &mut commands, commit, destinations, None)?;
      None
    }
    Action::Release {
      commit,
      destinations,
      repository,
      sha256,
    } => {
      check_commit(state, commit)?;
      Some(release(
        state,
        &mut commands,
        commit,
        destinations,
        repository,
        sha256,
      )?)
    }
    Action::Receive { .. } => None,
  };
  Ok(Plan { commands, archive })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn release_uploads_only_the_measured_snapshot() -> Result<()> {
    let root = tempfile::tempdir()?;
    let file = root.path().join(ARCHIVE);
    let bytes = b"reviewed artifact";
    let digest = format!("{:x}", Sha256::digest(bytes));
    fs::write(&file, bytes)?;
    let stage = snapshot(root.path(), &digest)?;
    fs::write(&file, b"different contents")?;
    assert_eq!(fs::read(stage.path().join(ARCHIVE))?, bytes);
    assert!(snapshot(root.path(), &digest).is_err());
    fs::write(&file, bytes)?;
    fs::hard_link(&file, root.path().join("shared"))?;
    assert!(snapshot(root.path(), &digest).is_err());
    Ok(())
  }
}
