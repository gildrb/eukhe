mod audio;
mod kokoro;
mod runtime;
pub mod salience;
mod text;
mod tokenizer;
mod whisper;

use std::path::PathBuf;

use eukhe_tiny::{CatalogModel, Engine, EngineOptions, ModelKind, WorkerFailure};

pub use audio::{read_wav, write_wav, AudioFileError};
use runtime::LazyModel;

/// Opens the engine of an installed model (an [`eukhe_tiny::EngineFactory`]).
/// Loads nothing yet: the first request (or `load`) does.
///
/// # Errors
///
/// [`WorkerFailure::Load`] when the options are invalid.
pub fn open(
  model: &'static CatalogModel,
  dir: PathBuf,
  options: &EngineOptions,
) -> Result<Box<dyn Engine>, WorkerFailure> {
  let runtime = runtime::Runtime::new(options)?;
  match model.kind {
    ModelKind::Text { template } => Ok(Box::new(text::TextEngine::new(dir, template, runtime))),
    ModelKind::SpeechToText => Ok(Box::new(LazyModel::<whisper::Whisper>::new(dir, runtime))),
    ModelKind::TextToSpeech => Ok(Box::new(LazyModel::<kokoro::Kokoro>::new(dir, runtime))),
  }
}
