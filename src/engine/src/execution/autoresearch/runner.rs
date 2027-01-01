use std::collections::HashMap;
use std::fs::File;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Context as _;
use eukhe_shell::{End, Shell, Sink, Steps, Stream};
use eukhe_types::path_policy::PathPolicy;
use tokio::sync::mpsc;

const MAX_LINE_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy)]
pub(super) struct Harness {
  pub(super) path: &'static str,
  pub(super) script: &'static str,
}

pub(super) const ROOT: Harness = Harness {
  path: "autoresearch.sh",
  script: "bash autoresearch.sh",
};

pub(super) const HARNESSES: [Harness; 2] = [
  ROOT,
  Harness {
    path: "tools/research/autoresearch.sh",
    script: "bash tools/research/autoresearch.sh",
  },
];

pub(super) fn discover(root: &Path) -> Option<Harness> {
  HARNESSES
    .into_iter()
    .find(|harness| root.join(harness.path).is_file())
}

pub(crate) const TIMEOUT_EXIT: i32 = 124;

pub(crate) struct RunGate {
  pub(crate) env: HashMap<String, String>,
  pub(crate) paths: PathPolicy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RunEnd {
  Exited(i32),
  TimedOut,
  Refused(String),
}

struct Lines {
  log: Mutex<File>,
  partial: tokio::sync::Mutex<HashMap<Stream, Vec<u8>>>,
  sender: mpsc::Sender<anyhow::Result<String>>,
}

impl Lines {
  async fn send(&self, stream: Stream, bytes: &[u8]) -> bool {
    if stream != Stream::Stdout {
      return true;
    }
    let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
    self
      .sender
      .send(Ok(String::from_utf8_lossy(bytes).into_owned()))
      .await
      .is_ok()
  }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Sink for Lines {
  async fn begin(&self, _step: u64, _command: &str) {}

  async fn output(&self, _step: u64, stream: Stream, bytes: &[u8]) {
    let written = lock(&self.log).write_all(bytes);
    if let Err(error) = written {
      let _ = self.sender.send(Err(error.into())).await;
      return;
    }
    let mut partial = self.partial.lock().await;
    let buffer = partial.entry(stream).or_default();
    for piece in bytes.split_inclusive(|byte| *byte == b'\n') {
      let complete = piece.strip_suffix(b"\n");
      let data = complete.unwrap_or(piece);
      if data.len() > MAX_LINE_BYTES - buffer.len() {
        let _ = self.sender.send(Err(anyhow::anyhow!(
          "benchmark output line exceeds {MAX_LINE_BYTES} bytes; split the output into shorter lines"
        ))).await;
        return;
      }
      if complete.is_some() && buffer.is_empty() {
        if !self.send(stream, data).await {
          return;
        }
        continue;
      }
      buffer.extend_from_slice(data);
      if complete.is_some() {
        if !self.send(stream, buffer).await {
          return;
        }
        buffer.clear();
      }
    }
  }

  async fn end(&self, _step: u64, _status: i32) {
    for (stream, rest) in self.partial.lock().await.drain() {
      if !rest.is_empty() && !self.send(stream, &rest).await {
        return;
      }
    }
  }
}

/// # Errors
pub(super) async fn run(
  gate: RunGate,
  steps: Arc<impl Steps + Send + 'static>,
  root: PathBuf,
  harness: Harness,
  log: &super::store::Artifact<'_>,
  timeout: Duration,
  mut on_line: impl FnMut(String) -> anyhow::Result<()>,
) -> anyhow::Result<RunEnd> {
  let file = log
    .create()
    .with_context(|| format!("could not create {}", log.path().display()))?;
  let (sender, mut receiver) = mpsc::channel(16);
  let lines = Arc::new(Lines {
    log: Mutex::new(file),
    partial: tokio::sync::Mutex::default(),
    sender,
  });
  let task = {
    let lines = Arc::clone(&lines);
    tokio::spawn(async move {
      let RunGate { env, paths } = gate;
      Shell::new(root, env, "bash")
        .run(harness.script, &paths, &*steps, &*lines)
        .await
    })
  };
  let abort = AbortOnDrop(task.abort_handle());
  let deadline = tokio::time::Instant::now() + timeout;
  let mut task = task;
  let ran = loop {
    tokio::select! {
        line = receiver.recv() => {
            if let Some(line) = line {
                on_line(line?)?;
            }
        }
        ran = &mut task => break Some(ran),
        () = tokio::time::sleep_until(deadline) => break None,
    }
  };
  drop(abort);
  while let Ok(line) = receiver.try_recv() {
    on_line(line?)?;
  }
  lock(&lines.log)
    .sync_data()
    .with_context(|| format!("could not sync {}", log.path().display()))?;
  let ran = match ran {
    Some(Ok(ran)) => ran,
    Some(Err(error)) => anyhow::bail!("the benchmark's task failed: {error}"),
    None => return Ok(RunEnd::TimedOut),
  };
  Ok(match ran.end {
    End::Finished { status } | End::Exited { status } => RunEnd::Exited(status),
    End::Refused { command, own, .. } => {
      RunEnd::Refused(format!("`{command}` did not run: {own}."))
    }
    End::Rejected { command, .. } => RunEnd::Refused(format!(
      "`{command}` did not run: {}.",
      crate::execution::editor_permission::EDITOR_REFUSED
    )),
    End::Unclaimed { reason, .. } => RunEnd::Refused(reason),
  })
}

struct AbortOnDrop(tokio::task::AbortHandle);

impl Drop for AbortOnDrop {
  fn drop(&mut self) {
    self.0.abort();
  }
}
