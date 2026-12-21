//! The model projection of one run's output, bounded once: an `python`
//! cell (its streamed chunks, then its result value, traceback, and
//! background output) or a user `!bash` command.
//!
//! Every chunk passes through one [`BoundedOutput`], bounded by the run's
//! [`Truncation`] (the call's, or the default bound for a user command).
//! While the output fits the bound it is kept whole. Past the bound it is
//! spilled to an artifact file in the session directory, and memory keeps
//! only the head (half the bound) and a window over the tail. The
//! projection is the head and the tail; one `output_bounded` diagnostic
//! names the omitted middle and the artifact, so the result stays within
//! the Harness's own bound: the kept bytes and the omitted bytes are every
//! byte of the output. Under the opt-out ([`Truncation::Off`]) the output
//! is kept whole.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::{mpsc, oneshot};

use eukhe_durable::harness::types::{
  LineSpan, OmittedAt, OmittedOutput, OutputRetain, ToolDiagnostic, ToolDiagnosticSeverity,
};
use eukhe_durable::harness::{bound_output, OutputLimits, Truncation};

const ARTIFACT_DIR: &str = "tool-output";
const ARTIFACT_CHUNK_BYTES: usize = 64 * 1024;
const ARTIFACT_QUEUE_CHUNKS: usize = 16;

#[derive(Debug, thiserror::Error)]
enum SpillError {
  #[error("the session has no storage directory")]
  NoStorageDir,
  #[error("saving it to {} failed: {source}", path.display())]
  Save {
    path: PathBuf,
    #[source]
    source: std::io::Error,
  },
  #[error("writing the full output failed: {0}")]
  Write(#[source] std::io::Error),
}

type ArtifactResult = Result<PathBuf, Arc<SpillError>>;
type ArtifactOpener =
  Box<dyn FnOnce(&Path) -> std::io::Result<Box<dyn std::io::Write + Send>> + Send>;

enum ArtifactMessage {
  Write(Vec<u8>),
  Flush(oneshot::Sender<ArtifactResult>),
}

#[derive(Clone)]
struct Artifact {
  tx: mpsc::Sender<ArtifactMessage>,
}

fn open_artifact(path: &Path) -> std::io::Result<Box<dyn std::io::Write + Send>> {
  if let Some(parent) = path.parent() {
    std::fs::create_dir_all(parent)?;
  }
  Ok(Box::new(std::io::BufWriter::with_capacity(
    ARTIFACT_CHUNK_BYTES,
    std::fs::File::create(path)?,
  )))
}

fn worker_stopped() -> Arc<SpillError> {
  Arc::new(SpillError::Write(std::io::Error::new(
    std::io::ErrorKind::BrokenPipe,
    "the output artifact worker stopped",
  )))
}

impl Artifact {
  fn start(path: PathBuf, initial: String, open: ArtifactOpener) -> Result<Self, Arc<SpillError>> {
    let (tx, mut rx) = mpsc::channel(ARTIFACT_QUEUE_CHUNKS);
    let error_path = path.clone();
    std::thread::Builder::new()
      .name("output-artifact".to_owned())
      .spawn(move || {
        // Move the existing retained prefix, rather than copying or queueing
        // an arbitrarily large retention window. It is at most the configured
        // byte bound plus one 64 KiB append. Further queued data is <= 1 MiB,
        // plus one in-flight chunk and the 64 KiB file buffer.
        let mut writer = open(&path)
          .and_then(|mut file| file.write_all(initial.as_bytes()).map(|()| file))
          .map_err(|source| {
            Arc::new(SpillError::Save {
              path: path.clone(),
              source,
            })
          });
        drop(initial);
        while let Some(message) = rx.blocking_recv() {
          match message {
            ArtifactMessage::Write(bytes) => {
              if let Ok(file) = &mut writer {
                if let Err(source) = file.write_all(&bytes) {
                  writer = Err(Arc::new(SpillError::Write(source)));
                }
              }
            }
            ArtifactMessage::Flush(reply) => {
              if let Ok(file) = &mut writer {
                if let Err(source) = file.flush() {
                  writer = Err(Arc::new(SpillError::Write(source)));
                }
              }
              // Cancelling a projection does not cancel accepted writes.
              let _ = reply.send(writer.as_ref().map(|_| path.clone()).map_err(Arc::clone));
            }
          }
        }
      })
      .map_err(|source| {
        Arc::new(SpillError::Save {
          path: error_path,
          source,
        })
      })?;
    Ok(Self { tx })
  }

  async fn flush(&self) -> Result<oneshot::Receiver<ArtifactResult>, Arc<SpillError>> {
    let permit = self.tx.reserve().await.map_err(|_| worker_stopped())?;
    let (tx, rx) = oneshot::channel();
    permit.send(ArtifactMessage::Flush(tx));
    Ok(rx)
  }
}

struct Spilled {
  head: String,
  artifact: Result<Artifact, Arc<SpillError>>,
}

struct OutputState {
  bound: Option<OutputLimits>,
  artifact_path: Option<PathBuf>,
  window: String,
  spilled: Option<Spilled>,
  bytes: u64,
  newlines: u64,
  #[cfg(test)]
  artifact_opener: Option<ArtifactOpener>,
}

/// One run's output. The async order gate owns append/flush ordering; the
/// metadata mutex protects only bounded memory work, never IO or capacity waits.
/// Saturation pauses the producer, not an executor thread or metadata reader.
pub struct BoundedOutput {
  state: Mutex<OutputState>,
  order: tokio::sync::Mutex<()>,
}

fn newlines(text: &str) -> u64 {
  text.bytes().filter(|&byte| byte == b'\n').count() as u64
}

fn half(bound: OutputLimits, retain: OutputRetain) -> OutputLimits {
  OutputLimits {
    max_bytes: bound.max_bytes / 2,
    max_lines: bound.max_lines / 2,
    retain,
  }
}

impl OutputState {
  fn trim_window(&mut self, bound: OutputLimits) {
    let tail = bound.max_bytes / 2;
    if self.window.len() > 2 * (tail + 1) {
      let mut start = self.window.len() - (tail + 1);
      while !self.window.is_char_boundary(start) {
        start -= 1;
      }
      self.window.drain(..start);
    }
  }

  fn append(&mut self, text: &str) {
    self.bytes += text.len() as u64;
    self.newlines += newlines(text);
    self.window.push_str(text);
    let Some(bound) = self.bound else {
      return;
    };
    if self.spilled.is_some() {
      self.trim_window(bound);
      return;
    }
    let lines = self.newlines + u64::from(!self.window.ends_with('\n'));
    if self.bytes <= bound.max_bytes as u64 && lines <= bound.max_lines as u64 {
      return;
    }
    let head = bound_output(&self.window, &half(bound, OutputRetain::Head)).text;
    let artifact = self
      .artifact_path
      .clone()
      .ok_or_else(|| Arc::new(SpillError::NoStorageDir))
      .and_then(|path| {
        let initial = std::mem::take(&mut self.window);
        // Preserve the tail's preceding byte, which identifies its first line.
        let mut start = initial.len().saturating_sub(bound.max_bytes / 2 + 1);
        while !initial.is_char_boundary(start) {
          start -= 1;
        }
        initial[start..].clone_into(&mut self.window);
        #[cfg(test)]
        let open = self
          .artifact_opener
          .take()
          .unwrap_or_else(|| Box::new(open_artifact));
        #[cfg(not(test))]
        let open = Box::new(open_artifact);
        Artifact::start(path, initial, open)
      });
    self.spilled = Some(Spilled { head, artifact });
    self.trim_window(bound);
  }
}

impl BoundedOutput {
  /// The artifact, if needed, is `<storage_dir>/tool-output/<name>.txt`.
  #[must_use]
  pub fn in_session(storage_dir: Option<&Path>, name: &str, truncation: Truncation) -> Self {
    Self {
      state: Mutex::new(OutputState {
        bound: truncation.limits(),
        artifact_path: storage_dir.map(|dir| dir.join(ARTIFACT_DIR).join(format!("{name}.txt"))),
        window: String::new(),
        spilled: None,
        bytes: 0,
        newlines: 0,
        #[cfg(test)]
        artifact_opener: None,
      }),
      order: tokio::sync::Mutex::new(()),
    }
  }

  #[cfg(test)]
  pub(crate) fn set_artifact_opener(&mut self, open: ArtifactOpener) {
    self
      .state
      .get_mut()
      .unwrap_or_else(PoisonError::into_inner)
      .artifact_opener = Some(open);
  }

  /// Accepted output bytes, including bytes no longer retained in memory.
  #[must_use]
  pub fn bytes(&self) -> u64 {
    self
      .state
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .bytes
  }

  /// Requires the async order gate. Reserve before changing metadata, so
  /// cancelling a capacity wait neither admits nor loses a chunk.
  async fn append(&self, mut text: &str) {
    loop {
      let mut end = text.len().min(ARTIFACT_CHUNK_BYTES);
      while !text.is_char_boundary(end) {
        end -= 1;
      }
      let (chunk, rest) = text.split_at(end);
      let artifact = {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state
          .spilled
          .as_ref()
          .and_then(|spilled| spilled.artifact.as_ref().ok())
          .cloned()
      };
      let reservation = match artifact {
        Some(artifact) => Some(
          artifact
            .tx
            .reserve_owned()
            .await
            .map_err(|_| worker_stopped()),
        ),
        None => None,
      };
      {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match reservation {
          Some(Ok(permit)) => {
            state.append(chunk);
            permit.send(ArtifactMessage::Write(chunk.as_bytes().to_vec()));
          }
          Some(Err(error)) => {
            if let Some(spilled) = &mut state.spilled {
              spilled.artifact = Err(error);
            }
            state.append(chunk);
          }
          None => state.append(chunk),
        }
      }
      if rest.is_empty() {
        return;
      }
      text = rest;
    }
  }

  /// Append in arrival order, applying async backpressure at queue saturation.
  pub async fn push(&self, text: &str) {
    let _order = self.order.lock().await;
    self.append(text).await;
  }

  /// Append a part on its own line and report its line span.
  pub async fn push_part(&self, text: &str) -> LineSpan {
    let _order = self.order.lock().await;
    let separated = {
      let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
      state.bytes > 0 && !state.window.ends_with('\n')
    };
    if separated {
      self.append("\n").await;
    }
    let first = self
      .state
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .newlines
      + 1;
    self.append(text).await;
    let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
    LineSpan {
      first,
      last: state.newlines + u64::from(!text.ends_with('\n')),
    }
  }

  /// Finish after the ordered artifact flush barrier, if spilled.
  pub async fn finish(self) -> (String, Option<ToolDiagnostic>) {
    self.projection().await
  }

  /// Snapshot the output and flush exactly after all preceding appends.
  /// Neither capacity admission nor the flush reply holds the metadata mutex.
  pub async fn projection(&self) -> (String, Option<ToolDiagnostic>) {
    let order = self.order.lock().await;
    let snapshot = {
      let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
      match (&state.spilled, state.bound) {
        (Some(spilled), Some(bound)) => {
          let head = &spilled.head;
          let tail = bound_output(&state.window, &half(bound, OutputRetain::Tail)).text;
          let after_line = newlines(head);
          let diagnostic = ToolDiagnostic {
            severity: ToolDiagnosticSeverity::Info,
            code: Some("output_bounded".to_owned()),
            message: "Output bounded to its head and tail.".to_owned(),
            omitted: Some(OmittedOutput {
              bytes: state.bytes - (head.len() + tail.len()) as u64,
              lines: state.newlines - after_line - newlines(&tail),
              at: OmittedAt::AfterLine(after_line),
            }),
            artifact: None,
            lines: None,
          };
          (
            head.clone() + &tail,
            Some((diagnostic, spilled.artifact.clone())),
          )
        }
        _ => (state.window.clone(), None),
      }
    };
    let (text, Some((mut diagnostic, artifact))) = snapshot else {
      return (snapshot.0, None);
    };
    let flush = match artifact {
      Ok(artifact) => artifact.flush().await,
      Err(reason) => Err(reason),
    };
    drop(order);
    let artifact = match flush {
      Ok(flush) => flush.await.unwrap_or_else(|_| Err(worker_stopped())),
      Err(reason) => Err(reason),
    };
    match artifact {
      Ok(path) => diagnostic.artifact = Some(path.to_string_lossy().into_owned()),
      Err(reason) => {
        diagnostic.message =
          format!("Output bounded to its head and tail; the full output was not kept: {reason}.");
      }
    }
    (text, Some(diagnostic))
  }
}

#[cfg(test)]
mod tests {
  use eukhe_types::output::{DEFAULT_MAX_BYTES, DEFAULT_MAX_LINES};

  use super::*;

  async fn bounded(
    storage_dir: Option<&Path>,
    chunks: &[&str],
  ) -> (String, Option<ToolDiagnostic>) {
    let output = BoundedOutput::in_session(storage_dir, "7", Truncation::default());
    for chunk in chunks {
      output.push(chunk).await;
    }
    output.finish().await
  }

  #[tokio::test]
  async fn output_within_the_bound_is_kept_whole_without_an_artifact() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let text = "line\n".repeat(DEFAULT_MAX_LINES as usize);
    assert_eq!(bounded(Some(dir.path()), &[&text]).await, (text, None));
    assert!(!dir.path().join(ARTIFACT_DIR).exists());
  }

  /// The end of a long output, where errors are, reaches the model; the
  /// whole output is in the artifact.
  #[tokio::test]
  async fn long_output_keeps_head_and_tail_and_spills_everything() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let path = dir.path().join("tool-output").join("7.txt");
    let lines: Vec<String> = (1..=5000).map(|n| format!("{n}\n")).collect();
    let chunks: Vec<&str> = lines.iter().map(String::as_str).collect();
    let (text, diagnostic) = bounded(Some(dir.path()), &chunks).await;
    let all = lines.concat();
    let head = lines[..1000].concat();
    let tail = lines[4000..].concat();
    assert_eq!(
      (text, diagnostic),
      (
        format!("{head}{tail}"),
        Some(ToolDiagnostic {
          severity: ToolDiagnosticSeverity::Info,
          code: Some("output_bounded".to_owned()),
          message: "Output bounded to its head and tail.".to_owned(),
          omitted: Some(OmittedOutput {
            bytes: (all.len() - head.len() - tail.len()) as u64,
            lines: 3000,
            at: OmittedAt::AfterLine(1000),
          }),
          artifact: Some(path.to_string_lossy().into_owned()),
          lines: None,
        })
      )
    );
    assert_eq!(std::fs::read_to_string(&path).expect("artifact"), all);
  }

  #[tokio::test]
  async fn a_session_without_storage_still_bounds_and_says_why_nothing_was_kept() {
    let big = "x".repeat(DEFAULT_MAX_BYTES as usize * 2);
    let (text, diagnostic) = bounded(None, &[&big]).await;
    assert_eq!(text.len(), DEFAULT_MAX_BYTES as usize);
    let diagnostic = diagnostic.expect("bounded");
    assert_eq!(
            (diagnostic.message.as_str(), diagnostic.artifact),
            (
                "Output bounded to its head and tail; the full output was not kept: the session has no storage directory.",
                None
            )
        );
  }

  /// The bound is the run's own: a call's limits bound it, and the opt-out
  /// keeps everything, kept plus omitted being every byte.
  #[tokio::test]
  async fn the_runs_truncation_sets_the_bound_and_the_opt_out_keeps_everything() {
    let text = "x".repeat(100);
    let small = Truncation::On(OutputLimits {
      max_bytes: 40,
      max_lines: 10,
      retain: OutputRetain::Tail,
    });
    let capped = BoundedOutput::in_session(None, "7", small);
    capped.push(&text).await;
    let (kept, diagnostic) = capped.finish().await;
    let omitted = diagnostic.and_then(|diagnostic| diagnostic.omitted);
    assert_eq!(
      (
        kept.len() as u64 + omitted.map_or(0, |omitted| omitted.bytes),
        omitted.is_some()
      ),
      (100, true)
    );
    let whole = BoundedOutput::in_session(None, "7", Truncation::Off);
    let huge = "y".repeat(DEFAULT_MAX_BYTES as usize * 3);
    whole.push(&huge).await;
    assert_eq!(whole.finish().await, (huge, None));
  }

  #[tokio::test]
  async fn a_part_starts_on_its_own_line_and_reports_its_lines() {
    let output = BoundedOutput::in_session(None, "7", Truncation::default());
    output.push("cell").await;
    let span = output.push_part("late\nfrom a thread\n").await;
    assert_eq!(
      (span, output.finish().await),
      (
        LineSpan { first: 2, last: 3 },
        ("cell\nlate\nfrom a thread\n".to_owned(), None)
      )
    );
  }

  fn paused_output() -> (
    tempfile::TempDir,
    BoundedOutput,
    std::sync::mpsc::SyncSender<()>,
  ) {
    let dir = tempfile::TempDir::new().expect("artifact directory");
    let (release, gate) = std::sync::mpsc::sync_channel(1);
    let mut output = BoundedOutput::in_session(
      Some(dir.path()),
      "paused",
      Truncation::On(OutputLimits {
        max_bytes: 32,
        max_lines: 8,
        retain: OutputRetain::Tail,
      }),
    );
    output.set_artifact_opener(Box::new(move |path| {
      gate
        .recv_timeout(std::time::Duration::from_secs(2))
        .map_err(|error| std::io::Error::other(error.to_string()))?;
      open_artifact(path)
    }));
    (dir, output, release)
  }

  /// More than a full queue: the producer must yield, metadata stays
  /// available, and a projection serializes after the entire append.
  #[tokio::test(flavor = "current_thread")]
  async fn saturated_output_yields_the_executor_and_metadata_without_losing_bytes() {
    use futures::FutureExt;
    let (dir, output, release) = paused_output();
    let text: String = (b'a'..=b't')
      .map(|byte| (byte as char).to_string().repeat(ARTIFACT_CHUNK_BYTES))
      .collect();
    let producer = output.push(&text);
    tokio::pin!(producer);
    assert!(
      producer.as_mut().now_or_never().is_none(),
      "full queue must backpressure"
    );
    assert_eq!(
      output.bytes(),
      ((ARTIFACT_QUEUE_CHUNKS + 1) * ARTIFACT_CHUNK_BYTES) as u64
    );
    let projection = output.projection();
    tokio::pin!(projection);
    assert!(
      projection.as_mut().now_or_never().is_none(),
      "projection follows pending append"
    );
    tokio::time::timeout(std::time::Duration::from_secs(1), tokio::spawn(async { 7 }))
      .await
      .expect("single-thread heartbeat")
      .expect("heartbeat task");
    // Both producer and projection are pending, but metadata is not locked.
    assert!(output.bytes() < text.len() as u64);
    release.send(()).expect("release storage");
    let ((), (kept, diagnostic)) = tokio::time::timeout(std::time::Duration::from_secs(2), async {
      tokio::join!(&mut producer, &mut projection)
    })
    .await
    .expect("ordered output and flush");
    let diagnostic = diagnostic.expect("bounded output");
    assert_eq!(output.bytes(), text.len() as u64);
    assert_eq!(
      kept.len() as u64 + diagnostic.omitted.expect("omitted bytes").bytes,
      output.bytes()
    );
    assert_eq!(
      std::fs::read(dir.path().join("tool-output/paused.txt")).expect("artifact"),
      text.as_bytes(),
    );
  }

  /// A flush needs a queue slot too. It must not synchronously wait for
  /// that slot while holding metadata or the executor's only thread.
  #[tokio::test(flavor = "current_thread")]
  async fn saturated_flush_admission_yields_and_preserves_accepted_output() {
    use futures::FutureExt;
    let (dir, output, release) = paused_output();
    let text = "z".repeat((ARTIFACT_QUEUE_CHUNKS + 1) * ARTIFACT_CHUNK_BYTES);
    output.push(&text).await;
    let projection = output.projection();
    tokio::pin!(projection);
    assert!(
      projection.as_mut().now_or_never().is_none(),
      "flush queue is saturated"
    );
    assert_eq!(output.bytes(), text.len() as u64);
    tokio::time::timeout(std::time::Duration::from_secs(1), tokio::spawn(async {}))
      .await
      .expect("heartbeat while flush admission waits")
      .expect("heartbeat task");
    release.send(()).expect("release storage");
    let (_, diagnostic) = tokio::time::timeout(std::time::Duration::from_secs(2), projection)
      .await
      .expect("flush completes");
    assert!(diagnostic.expect("bounded output").artifact.is_some());
    assert_eq!(
      std::fs::read(dir.path().join("tool-output/paused.txt")).expect("artifact"),
      text.as_bytes(),
    );
  }

  #[derive(Clone, Copy, Debug)]
  enum Failure {
    Create,
    Write,
    Flush,
  }

  struct FailingWriter(Failure);

  impl std::io::Write for FailingWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
      match self.0 {
        Failure::Write => Err(std::io::Error::other("injected write failure")),
        Failure::Create | Failure::Flush => Ok(bytes.len()),
      }
    }

    fn flush(&mut self) -> std::io::Result<()> {
      match self.0 {
        Failure::Flush => Err(std::io::Error::other("injected flush failure")),
        Failure::Create | Failure::Write => Ok(()),
      }
    }
  }

  #[tokio::test]
  async fn artifact_io_failures_are_reported_and_never_publish_a_partial_path() {
    let dir = tempfile::TempDir::new().expect("artifact directory");
    for (failure, message) in [
      (Failure::Create, "injected create failure"),
      (Failure::Write, "injected write failure"),
      (Failure::Flush, "injected flush failure"),
    ] {
      let mut output = BoundedOutput::in_session(
        Some(dir.path()),
        "failed",
        Truncation::On(OutputLimits {
          max_bytes: 32,
          max_lines: 8,
          retain: OutputRetain::Tail,
        }),
      );
      output.set_artifact_opener(Box::new(move |_| match failure {
        Failure::Create => Err(std::io::Error::other("injected create failure")),
        Failure::Write | Failure::Flush => Ok(Box::new(FailingWriter(failure))),
      }));
      output.push(&"α\n".repeat(32)).await;
      for _ in 0..2 {
        output.push("last\n").await;
        let (text, diagnostic) =
          tokio::time::timeout(std::time::Duration::from_secs(2), output.projection())
            .await
            .expect("artifact failure reaches the projection");
        let diagnostic = diagnostic.expect("bounded diagnostic");
        assert!(
          diagnostic.message.contains(message),
          "{failure:?}: {}",
          diagnostic.message
        );
        assert_eq!(diagnostic.artifact, None, "{failure:?}");
        assert_eq!(
          text.len() as u64 + diagnostic.omitted.expect("exact omitted bytes").bytes,
          output.bytes(),
          "{failure:?}",
        );
      }
    }
  }
}
