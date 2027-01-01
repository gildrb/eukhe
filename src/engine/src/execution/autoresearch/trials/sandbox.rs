use std::future::Future;
use std::sync::Mutex;

use anyhow::{bail, ensure, Context as _, Result};
use eukhe_shell::{End, Shell, Sink, StepRun, Steps, Stream};
use eukhe_types::path_policy::PathPolicy;
use eukhe_types::shell::ShellEffects;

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

pub(super) struct SampleSteps<'a, S> {
  pub(super) steps: &'a S,
  pub(super) id: u64,
}

impl<S: Steps> Steps for SampleSteps<'_, S> {
  fn allows(
    &self,
    _: u64,
    command: &str,
    effects: ShellEffects,
  ) -> impl Future<Output = bool> + Send {
    self.steps.allows(self.id, command, effects)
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

pub(super) async fn sample(
  tree: &TrialTree,
  harness: Harness,
  policy: &PathPolicy,
  steps: &impl Steps,
  spec: &Spec,
) -> Result<f64> {
  tree.verify().await?;
  let path = std::env::var_os("PATH").context("missing system PATH for bwrap")?;
  let dirs = std::env::split_paths(&path).filter(|dir| dir.is_absolute());
  let path = std::env::join_paths(dirs)?
    .into_string()
    .map_err(|_| anyhow::anyhow!("invalid system PATH"))?;
  let mut shell = Shell::new(tree.root(), [("PATH".to_owned(), path)], "bash");
  let output = Output::default();
  let command = format!("{SANDBOX} {}", harness.script);
  let ran = shell.run(&command, policy, steps, &output).await;
  tree.verify().await?;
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
