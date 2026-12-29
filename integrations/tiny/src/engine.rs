use std::path::PathBuf;

use crate::catalog::CatalogModel;
use crate::protocol::{
  Audio, ChatReply, ChatRequest, SpeakRequest, TranscribeRequest, Transcript, WorkerFailure,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Device {
  Cpu,
  Other(String),
}

impl Device {
  #[must_use]
  pub fn as_str(&self) -> &str {
    match self {
      Self::Cpu => "cpu",
      Self::Other(word) => word,
    }
  }

  #[must_use]
  pub fn parse(word: &str) -> Self {
    match word {
      "cpu" | "" => Self::Cpu,
      other => Self::Other(other.to_owned()),
    }
  }
}

impl std::fmt::Display for Device {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(self.as_str())
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineOptions {
  pub device: Device,
  pub dtype: String,
  pub runtime_library: PathBuf,
}

fn unsupported(op: &'static str) -> WorkerFailure {
  WorkerFailure::Unsupported { op: op.to_owned() }
}

pub trait Engine: Send + 'static {
  /// # Errors
  fn load(&mut self) -> Result<(), WorkerFailure>;

  /// # Errors
  fn chat(&mut self, _request: &ChatRequest) -> Result<ChatReply, WorkerFailure> {
    Err(unsupported("chat"))
  }

  /// # Errors
  fn transcribe(&mut self, _request: &TranscribeRequest) -> Result<Transcript, WorkerFailure> {
    Err(unsupported("transcribe"))
  }

  /// # Errors
  fn speak(&mut self, _request: &SpeakRequest) -> Result<Audio, WorkerFailure> {
    Err(unsupported("speak"))
  }
}

pub type EngineFactory =
  fn(&'static CatalogModel, PathBuf, &EngineOptions) -> Result<Box<dyn Engine>, WorkerFailure>;
