use std::future::Future;
use std::sync::Mutex;

use anyhow::{bail, ensure, Context as _, Result};
use eukhe_shell::{End, Shell, Sink, StepRun, Steps, Stream};
use eukhe_types::path_policy::PathPolicy;
use eukhe_types::shell::ShellEffects;

use super::super::trial_tree::Contents;
use super::{Harness, Spec, TrialTree};

const MAX_BYTES: usize = 1 << 20;
const SANDBOX: &str = "bwrap --unshare-all --die-with-parent --new-session \
  --ro-bind-try /nix/store /nix/store --ro-bind-try /run/current-system/sw /run/current-system/sw \
  --ro-bind /usr /usr --ro-bind /bin /bin --ro-bind-try /lib /lib --ro-bind-try /lib64 /lib64 \
  --proc /proc --dev /dev --tmpfs /tmp --ro-bind . /work --chdir /work --clearenv \
  --setenv PATH /run/current-system/sw/bin:/usr/bin:/bin --setenv HOME /tmp";

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(super) struct InvalidSample(String);

#[derive(Default)]
struct Capture {
  stdout: Vec<u8>,
  bytes: usize,
}

#[derive(Default)]
struct Output(Mutex<Capture>);

impl Sink for Output {
  async fn begin(&self, _: u64, _: &str) {}

  fn output(
    &self,
    _: u64,
    stream: Stream,
    bytes: &[u8],
  ) -> impl std::future::Future<Output = ()> + Send {
    if let Ok(mut capture) = self.0.lock() {
      capture.bytes = capture.bytes.saturating_add(bytes.len());
      if stream == Stream::Stdout && capture.bytes <= MAX_BYTES {
        capture.stdout.extend_from_slice(bytes);
      }
    }
    std::future::ready(())
  }

  async fn end(&self, _: u64, _: i32) {}
}

impl Output {
  fn score(self, spec: &Spec) -> Result<f64> {
    let capture = self
      .0
      .into_inner()
      .map_err(|_| anyhow::anyhow!("trial capture failed"))?;
    ensure!(capture.bytes <= MAX_BYTES, "trial output exceeds 1 MiB");
    let text = std::str::from_utf8(&capture.stdout)?;
    let lines: Vec<_> = text
      .lines()
      .filter(|line| line.trim_start().starts_with("METRIC"))
      .map(str::to_owned)
      .collect();
    ensure!(lines.len() <= 256, "too many trial metrics");
    spec.sample(&lines)
  }
}

struct SampleSteps<'a, S> {
  tree: &'a TrialTree,
  steps: &'a S,
  id: u64,
}

impl<S: Steps> Steps for SampleSteps<'_, S> {
  async fn allows(&self, _: u64, command: &str, effects: ShellEffects) -> bool {
    self.steps.allows(self.id, command, effects).await
      && matches!(self.tree.verify().await, Ok(Contents::Pristine))
  }

  fn claim(
    &self,
    paths: Vec<std::path::PathBuf>,
  ) -> impl Future<Output = Result<(), String>> + Send {
    self.steps.claim(paths)
  }

  async fn ran(&self, ran: &StepRun) {
    self
      .steps
      .ran(&StepRun {
        step: self.id,
        ..ran.clone()
      })
      .await;
  }
}

fn launcher_path(search: &std::ffi::OsStr, policy: &PathPolicy) -> Result<String> {
  let dirs = std::env::split_paths(search).filter_map(|dir| {
    if !dir.is_absolute() {
      return None;
    }
    let dir = dir.canonicalize().ok()?;
    let launcher = dir.join("bwrap").canonicalize().ok()?;
    policy
      .roots()
      .iter()
      .all(|root| !dir.starts_with(root) && !launcher.starts_with(root))
      .then_some(dir)
  });
  let path = std::env::join_paths(dirs)?
    .into_string()
    .map_err(|_| anyhow::anyhow!("invalid system PATH"))?;
  ensure!(!path.is_empty(), "missing trusted bwrap outside workspace");
  Ok(path)
}

pub(super) async fn sample(
  tree: &TrialTree,
  harness: Harness,
  policy: &PathPolicy,
  steps: &impl Steps,
  id: u64,
  spec: &Spec,
) -> Result<f64> {
  let run = SampleSteps { tree, steps, id };
  let search = std::env::var_os("PATH").context("missing system PATH for bwrap")?;
  let path = launcher_path(&search, policy)?;
  let mut shell = Shell::new(tree.root(), [("PATH".to_owned(), path)], "bash");
  let output = Output::default();
  let command = format!("{SANDBOX} {}", harness.script);
  let ran = shell.run(&command, policy, &run, &output).await;
  ensure!(
    tree.verify().await? == Contents::Pristine,
    "trial outputs cannot become sample inputs"
  );
  match ran.end {
    End::Finished { status: 0 } => output
      .score(spec)
      .map_err(|error| InvalidSample(error.to_string()).into()),
    End::Finished { status } | End::Exited { status } => {
      Err(InvalidSample(format!("sandboxed benchmark exited {status}")).into())
    }
    End::Unclaimed { reason, .. } => bail!("trial refused: {reason}"),
    End::Refused { own, .. } => bail!("trial refused: {own}"),
    End::Rejected { .. } => bail!("trial execution refused"),
  }
}

#[cfg(test)]
mod tests {
  use std::fs;
  use std::os::unix::fs::symlink;

  use eukhe_platform::path_policy::resolve_policy;

  use super::*;

  #[test]
  fn launcher_search_rejects_workspace_aliases_and_empty_path_fallback() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let outside = tempfile::tempdir()?;
    let root = workspace.path();
    let policy = resolve_policy(vec![root.to_owned()], Vec::new(), Vec::new(), Vec::new());
    fs::write(root.join("bwrap"), "")?;
    let alias = outside.path().join("bin");
    symlink(root, &alias)?;
    symlink(root.join("bwrap"), outside.path().join("bwrap"))?;
    let search = std::env::join_paths([root, &alias, outside.path()])?;
    assert!(launcher_path(&search, &policy).is_err());
    assert!(launcher_path(std::ffi::OsStr::new(".:"), &policy).is_err());
    let trusted = tempfile::tempdir()?;
    fs::write(trusted.path().join("bwrap"), "")?;
    let search = std::env::join_paths([outside.path(), trusted.path()])?;
    assert_eq!(
      std::path::Path::new(&launcher_path(&search, &policy)?),
      trusted.path().canonicalize()?
    );
    Ok(())
  }
}
