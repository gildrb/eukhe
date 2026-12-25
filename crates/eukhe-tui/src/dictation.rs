use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, BufReader};
use tokio::sync::{mpsc, oneshot};

pub const SAMPLE_RATE: u32 = 16_000;

const HOLD_FIRST_REPEAT: Duration = Duration::from_millis(800);

const HOLD_RELEASE: Duration = Duration::from_millis(300);

pub type DictationFuture<T> = Pin<Box<dyn Future<Output = Result<T, DictationError>> + Send>>;

#[derive(Debug, thiserror::Error)]
pub enum DictationError {
  #[error(transparent)]
  Backend(Box<dyn std::error::Error + Send + Sync>),
  #[error("cannot make a temporary WAV file: {0}")]
  TempFile(#[source] std::io::Error),
  #[error("cannot start {}: {source}", program.display())]
  Start {
    program: PathBuf,
    #[source]
    source: std::io::Error,
  },
  #[error(
        "no audio recorder found; install one of: {}",
        programs.iter().map(|program| program.display().to_string()).collect::<Vec<_>>().join(", ")
    )]
  NoRecorder { programs: Vec<PathBuf> },
  #[error("{} has no output pipes", program.display())]
  NoPipes { program: PathBuf },
  #[error("cannot read {}: {source}", program.display())]
  Read {
    program: PathBuf,
    #[source]
    source: std::io::Error,
  },
  #[error("cannot stop {}: {source}", program.display())]
  Stop {
    program: PathBuf,
    #[source]
    source: std::io::Error,
  },
  #[error("cannot wait for {}: {source}", program.display())]
  Wait {
    program: PathBuf,
    #[source]
    source: std::io::Error,
  },
  #[error("{} stopped: {status}", program.display())]
  Stopped {
    program: PathBuf,
    status: std::process::ExitStatus,
  },
  #[error("{}: {stderr}", program.display())]
  Failed { program: PathBuf, stderr: String },
  #[error("{} recorded no audio", program.display())]
  Silent { program: PathBuf },
  #[error("{} recorded no audio: {stderr}", program.display())]
  SilentWithStderr { program: PathBuf, stderr: String },
  #[error("cannot write {}: {source}", path.display())]
  Write {
    path: PathBuf,
    #[source]
    source: std::io::Error,
  },
}

pub trait Recorder: Send + Sync {
  fn record(&self, wav: PathBuf, stop: oneshot::Receiver<()>) -> DictationFuture<()>;
}

pub trait Transcriber: Send + Sync {
  fn transcribe(&self, wav: PathBuf) -> DictationFuture<String>;
}

#[derive(Clone)]
pub struct Dictation {
  pub recorder: Arc<dyn Recorder>,
  pub transcriber: Arc<dyn Transcriber>,
}

impl std::fmt::Debug for Dictation {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("Dictation").finish_non_exhaustive()
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trigger {
  Hold,
  Toggle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Signal {
  Held,
  Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
  Recording,
  Transcribing,
}

#[derive(Debug)]
pub(crate) struct DictationUpdate {
  pub(crate) take: u64,
  pub(crate) event: TakeEvent,
}

#[derive(Debug)]
pub(crate) enum TakeEvent {
  Transcribing,
  Transcript(String),
  Failed(DictationError),
}

#[tracing::instrument(skip(backends, signals, updates))]
pub(crate) async fn run_take(
  backends: Dictation,
  take: u64,
  trigger: Trigger,
  mut signals: mpsc::UnboundedReceiver<Signal>,
  updates: mpsc::UnboundedSender<DictationUpdate>,
) {
  let send = |event| {
    let _ = updates.send(DictationUpdate { take, event });
  };
  let wav = match tempfile::Builder::new()
    .prefix("eukhe-dictation-")
    .suffix(".wav")
    .tempfile()
  {
    Ok(file) => file,
    Err(error) => {
      send(TakeEvent::Failed(DictationError::TempFile(error)));
      return;
    }
  };
  let (stop_tx, stop_rx) = oneshot::channel();
  let recording = backends.recorder.record(wav.path().to_path_buf(), stop_rx);
  tokio::pin!(recording);
  let released = async {
    match trigger {
      Trigger::Toggle => while let Some(Signal::Held) = signals.recv().await {},
      Trigger::Hold => {
        let mut window = HOLD_FIRST_REPEAT;
        while let Ok(Some(Signal::Held)) = tokio::time::timeout(window, signals.recv()).await {
          window = HOLD_RELEASE;
        }
      }
    }
  };
  let recorded = tokio::select! {
      result = &mut recording => result,
      () = released => {
          let _ = stop_tx.send(());
          recording.await
      }
  };
  if let Err(error) = recorded {
    send(TakeEvent::Failed(error));
    return;
  }
  send(TakeEvent::Transcribing);
  (backends
    .transcriber
    .transcribe(wav.path().to_path_buf())
    .await)
    .map_or_else(
      |error| send(TakeEvent::Failed(error)),
      |text| send(TakeEvent::Transcript(text)),
    )
}

#[must_use]
pub fn wav_bytes(pcm: &[u8]) -> Vec<u8> {
  let data = &pcm[..pcm.len() & !1];
  let data_len = u32::try_from(data.len())
    .unwrap_or(u32::MAX)
    .min(u32::MAX - 36)
    & !1;
  let mut bytes = Vec::with_capacity(44 + data.len());
  bytes.extend_from_slice(b"RIFF");
  bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
  bytes.extend_from_slice(b"WAVEfmt ");
  bytes.extend_from_slice(&16u32.to_le_bytes());
  bytes.extend_from_slice(&1u16.to_le_bytes());
  bytes.extend_from_slice(&1u16.to_le_bytes());
  bytes.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
  bytes.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
  bytes.extend_from_slice(&2u16.to_le_bytes());
  bytes.extend_from_slice(&16u16.to_le_bytes());
  bytes.extend_from_slice(b"data");
  bytes.extend_from_slice(&data_len.to_le_bytes());
  bytes.extend_from_slice(&data[..data_len as usize]);
  bytes
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecorderProgram {
  pub program: PathBuf,
  pub args: Vec<String>,
}

impl RecorderProgram {
  fn new(program: &str, args: &[&str]) -> Self {
    Self {
      program: PathBuf::from(program),
      args: args.iter().map(ToString::to_string).collect(),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubprocessRecorder {
  pub programs: Vec<RecorderProgram>,
}

impl SubprocessRecorder {
  #[must_use]
  pub fn platform() -> Self {
    let programs = if cfg!(target_os = "macos") {
      vec![
        RecorderProgram::new(
          "sox",
          &[
            "-q",
            "-d",
            "-t",
            "raw",
            "-r",
            "16000",
            "-c",
            "1",
            "-b",
            "16",
            "-e",
            "signed-integer",
            "-L",
            "-",
          ],
        ),
        RecorderProgram::new(
          "ffmpeg",
          &[
            "-loglevel",
            "error",
            "-f",
            "avfoundation",
            "-i",
            ":0",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-f",
            "s16le",
            "-",
          ],
        ),
      ]
    } else {
      vec![
        RecorderProgram::new(
          "pw-record",
          &["--raw", "--rate=16000", "--channels=1", "--format=s16", "-"],
        ),
        RecorderProgram::new(
          "parec",
          &["--raw", "--format=s16le", "--rate=16000", "--channels=1"],
        ),
        RecorderProgram::new(
          "arecord",
          &["-q", "-t", "raw", "-f", "S16_LE", "-r", "16000", "-c", "1"],
        ),
      ]
    };
    Self { programs }
  }
}

impl Recorder for SubprocessRecorder {
  fn record(&self, wav: PathBuf, stop: oneshot::Receiver<()>) -> DictationFuture<()> {
    Box::pin(record_with(self.programs.clone(), wav, stop))
  }
}

#[tracing::instrument(skip(stop))]
async fn record_with(
  programs: Vec<RecorderProgram>,
  wav: PathBuf,
  stop: oneshot::Receiver<()>,
) -> Result<(), DictationError> {
  let mut started = None;
  for candidate in &programs {
    match tokio::process::Command::new(&candidate.program)
      .args(&candidate.args)
      .stdin(Stdio::null())
      .stdout(Stdio::piped())
      .stderr(Stdio::piped())
      .kill_on_drop(true)
      .spawn()
    {
      Ok(child) => {
        started = Some((candidate, child));
        break;
      }
      Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
      Err(source) => {
        return Err(DictationError::Start {
          program: candidate.program.clone(),
          source,
        })
      }
    }
  }
  let Some((candidate, mut child)) = started else {
    return Err(DictationError::NoRecorder {
      programs: programs
        .into_iter()
        .map(|candidate| candidate.program)
        .collect(),
    });
  };
  let program = candidate.program.clone();
  let (Some(stdout), Some(mut stderr)) = (child.stdout.take(), child.stderr.take()) else {
    return Err(DictationError::NoPipes { program });
  };
  let stderr_text = tokio::spawn(async move {
    let mut text = Vec::new();
    let _ = stderr.read_to_end(&mut text).await;
    String::from_utf8_lossy(&text).trim().to_owned()
  });
  let mut stdout = BufReader::new(stdout);
  let mut pcm = Vec::new();
  tokio::pin!(stop);
  let ended_by_itself = loop {
    tokio::select! {
        read = stdout.read_buf(&mut pcm) => match read {
            Ok(0) => break true,
            Ok(_) => {}
            Err(source) => return Err(DictationError::Read { program, source }),
        },
        _ = &mut stop => break false,
    }
  };
  if !ended_by_itself {
    if let Err(source) = child.start_kill() {
      return Err(DictationError::Stop { program, source });
    }
  }
  let status = match child.wait().await {
    Ok(status) => status,
    Err(source) => return Err(DictationError::Wait { program, source }),
  };
  let stderr = stderr_text.await.unwrap_or_default();
  if ended_by_itself && !status.success() {
    return Err(if stderr.is_empty() {
      DictationError::Stopped { program, status }
    } else {
      DictationError::Failed { program, stderr }
    });
  }
  if pcm.len() < 2 {
    return Err(if stderr.is_empty() {
      DictationError::Silent { program }
    } else {
      DictationError::SilentWithStderr { program, stderr }
    });
  }
  write_wav(&wav, &pcm).await
}

async fn write_wav(wav: &Path, pcm: &[u8]) -> Result<(), DictationError> {
  tokio::fs::write(wav, wav_bytes(pcm))
    .await
    .map_err(|source| DictationError::Write {
      path: wav.to_path_buf(),
      source,
    })
}

#[cfg(test)]
mod tests;
