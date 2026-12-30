use std::collections::HashMap;
use std::fs::File;
use std::future::{ready, Future};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Context as _;
use eukhe_shell::{End, Shell, Sink, Steps, Stream};
use eukhe_types::path_policy::PathPolicy;
use tokio::sync::mpsc;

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
  write_failed: Mutex<Option<std::io::Error>>,
  partial: Mutex<HashMap<Stream, Vec<u8>>>,
  sender: mpsc::UnboundedSender<String>,
}

impl Lines {
  fn send(&self, bytes: &[u8]) {
    let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
    let _ = self
      .sender
      .send(String::from_utf8_lossy(bytes).into_owned());
  }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Sink for Lines {
  async fn begin(&self, _step: u64, _command: &str) {}

  fn output(&self, _step: u64, stream: Stream, bytes: &[u8]) -> impl Future<Output = ()> + Send {
    if let Err(error) = lock(&self.log).write_all(bytes) {
      lock(&self.write_failed).get_or_insert(error);
    }
    let mut partial = lock(&self.partial);
    let buffer = partial.entry(stream).or_default();
    buffer.extend_from_slice(bytes);
    while let Some(end) = buffer.iter().position(|byte| *byte == b'\n') {
      let line: Vec<u8> = buffer.drain(..=end).collect();
      self.send(&line[..end]);
    }
    ready(())
  }

  fn end(&self, _step: u64, _status: i32) -> impl Future<Output = ()> + Send {
    for (_, rest) in lock(&self.partial).drain() {
      if !rest.is_empty() {
        self.send(&rest);
      }
    }
    ready(())
  }
}

/// # Errors
pub(super) async fn run(
  gate: RunGate,
  steps: Arc<impl Steps + Send + 'static>,
  root: PathBuf,
  harness: Harness,
  log: &Path,
  timeout: Duration,
  mut on_line: impl FnMut(String) -> anyhow::Result<()>,
) -> anyhow::Result<RunEnd> {
  let file = File::create(log).with_context(|| format!("could not create {}", log.display()))?;
  let (sender, mut receiver) = mpsc::unbounded_channel();
  let lines = Arc::new(Lines {
    log: Mutex::new(file),
    write_failed: Mutex::new(None),
    partial: Mutex::new(HashMap::new()),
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
                on_line(line)?;
            }
        }
        ran = &mut task => break Some(ran),
        () = tokio::time::sleep_until(deadline) => break None,
    }
  };
  drop(abort);
  while let Ok(line) = receiver.try_recv() {
    on_line(line)?;
  }
  if let Some(error) = lock(&lines.write_failed).take() {
    return Err(error).with_context(|| format!("could not write {}", log.display()));
  }
  lock(&lines.log)
    .sync_data()
    .with_context(|| format!("could not sync {}", log.display()))?;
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
