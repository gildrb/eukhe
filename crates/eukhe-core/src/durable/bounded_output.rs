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
    let Ok(permit) = self.tx.reserve().await else {
      return Err(::core::convert::Into::into(worker_stopped()));
    };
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
      let reservation = if let Some(artifact) = artifact {
        Some(
          artifact
            .tx
            .reserve_owned()
            .await
            .map_err(|_| worker_stopped()),
        )
      } else {
        None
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
#[path = "bounded_output_tests.rs"]
mod tests;
