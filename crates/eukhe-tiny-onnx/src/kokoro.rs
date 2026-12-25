mod g2p;
mod numbers;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eukhe_tiny::{Audio, Engine, SpeakRequest, WorkerFailure};
use ort::session::Session;
use ort::value::TensorRef;
use serde::Deserialize;

use crate::runtime::{inference, read_json, LazyModel, Runtime};
use g2p::Lexicon;

/// Kokoro's output rate.
const SAMPLE_RATE: u32 = 24_000;
/// The phoneme ids of one inference (the model's context is 512 with the
/// two pads).
const MAX_TOKENS: usize = 510;
/// The length of one style vector; a voice file holds one per token count.
const STYLE_SIZE: usize = 256;
/// The voice an empty request voice means.
const DEFAULT_VOICE: &str = "af_heart";
/// The padding id at both ends of the ids (`$`).
const PAD: i64 = 0;

/// The loaded Kokoro model. Each voice loads on its first request.
pub(crate) struct Kokoro {
  session: Session,
  /// Phoneme → id, without the pad.
  vocabulary: HashMap<char, i64>,
  lexicon: Lexicon,
  voices: Voices,
}

/// The style tables of the voices requested so far.
struct Voices {
  dir: PathBuf,
  loaded: HashMap<String, Vec<f32>>,
}

/// The part of `tokenizer.json` Kokoro needs.
#[derive(Deserialize)]
struct TokenizerFile {
  model: TokenizerModel,
}

#[derive(Deserialize)]
struct TokenizerModel {
  vocab: HashMap<String, i64>,
}

impl Kokoro {
  fn load(dir: &Path, runtime: &Runtime) -> Result<Self, WorkerFailure> {
    let tokenizer: TokenizerFile = read_json(&dir.join("tokenizer.json"))?;
    let vocabulary = tokenizer
      .model
      .vocab
      .into_iter()
      .filter(|(_, id)| *id != PAD)
      .filter_map(|(symbol, id)| symbol.parse::<char>().ok().map(|phoneme| (phoneme, id)))
      .collect();
    Ok(Self {
      vocabulary,
      lexicon: Lexicon::load(dir)?,
      session: runtime.session(&dir.join("onnx/model_quantized.onnx"))?,
      voices: Voices {
        dir: dir.join("voices"),
        loaded: HashMap::new(),
      },
    })
  }
}

impl Engine for LazyModel<Kokoro> {
  fn load(&mut self) -> Result<(), WorkerFailure> {
    self.get_or_load(Kokoro::load).map(|_| ())
  }

  fn speak(&mut self, request: &SpeakRequest) -> Result<Audio, WorkerFailure> {
    if !(request.speed.is_finite() && request.speed > 0.0) {
      return Err(inference(format!(
        "speed {} is not a positive rate",
        request.speed
      )));
    }
    let voice = if request.voice.is_empty() {
      DEFAULT_VOICE
    } else {
      request.voice.as_str()
    };
    let model = self.get_or_load(Kokoro::load)?;
    let styles = model.voices.get(voice)?;
    let sentences: Vec<Vec<i64>> = model
      .lexicon
      .sentences(&request.text)
      .iter()
      .map(|sentence| {
        sentence
          .chars()
          .filter_map(|phoneme| model.vocabulary.get(&phoneme).copied())
          .collect()
      })
      .collect();
    let Some(space) = model.vocabulary.get(&' ').copied() else {
      return Err(::core::convert::Into::into(WorkerFailure::Load {
        message: "tokenizer.json has no space phoneme".to_owned(),
      }));
    };
    let speed = [request.speed];
    let mut samples = Vec::new();
    for chunk in chunks(sentences, space) {
      let row = chunk.len().min(MAX_TOKENS - 1) * STYLE_SIZE;
      let style = &styles[row..row + STYLE_SIZE];
      let mut ids = Vec::with_capacity(chunk.len() + 2);
      ids.push(PAD);
      ids.extend(chunk);
      ids.push(PAD);
      let outputs = model
                .session
                .run(ort::inputs![
                    "input_ids" => TensorRef::from_array_view(([1, ids.len()], ids.as_slice())).map_err(inference)?,
                    "style" => TensorRef::from_array_view(([1, STYLE_SIZE], style)).map_err(inference)?,
                    "speed" => TensorRef::from_array_view(([1], &speed[..])).map_err(inference)?,
                ])
                .map_err(inference)?;
      let Some(waveform) = outputs.get("waveform") else {
        return Err(::core::convert::Into::into(inference(
          "the model has no `waveform` output",
        )));
      };
      let (_, waveform) = waveform.try_extract_tensor::<f32>().map_err(inference)?;
      samples.extend_from_slice(waveform);
    }
    Ok(Audio {
      sample_rate: SAMPLE_RATE,
      samples,
    })
  }
}

impl Voices {
  /// The `[510, 256]` style table of `voice` (`voices/<voice>.bin`, f32
  /// little-endian).
  fn get(&mut self, voice: &str) -> Result<&[f32], WorkerFailure> {
    if !self.loaded.contains_key(voice) {
      let path = self.dir.join(format!("{voice}.bin"));
      let named = !voice.is_empty()
        && voice
          .chars()
          .all(|letter| letter.is_ascii_alphanumeric() || letter == '_');
      if !named || !path.is_file() {
        let mut available: Vec<String> = std::fs::read_dir(&self.dir)
          .into_iter()
          .flatten()
          .filter_map(|entry| {
            let path = entry.ok()?.path();
            path.extension().filter(|extension| *extension == "bin")?;
            Some(path.file_stem()?.to_string_lossy().into_owned())
          })
          .collect();
        available.sort();
        return Err(inference(format!(
          "unknown voice `{voice}`; available: {}",
          available.join(", ")
        )));
      }
      let bytes = std::fs::read(&path).map_err(|error| WorkerFailure::Load {
        message: format!("{}: {error}", path.display()),
      })?;
      let expected = MAX_TOKENS * STYLE_SIZE * size_of::<f32>();
      if bytes.len() != expected {
        return Err(WorkerFailure::Load {
          message: format!(
            "{}: {} bytes, expected {expected}",
            path.display(),
            bytes.len()
          ),
        });
      }
      let styles = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|value| f32::from_le_bytes(*value))
        .collect();
      self.loaded.insert(voice.to_owned(), styles);
    }
    self
      .loaded
      .get(voice)
      .map(Vec::as_slice)
      .ok_or_else(|| inference(format!("voice `{voice}` did not load")))
  }
}

/// The sentences' ids grouped into chunks of at most [`MAX_TOKENS`],
/// sentences joined by `space`; a longer sentence splits at its last space
/// that fits, else at the limit.
fn chunks(sentences: Vec<Vec<i64>>, space: i64) -> Vec<Vec<i64>> {
  let mut chunks = Vec::new();
  let mut current: Vec<i64> = Vec::new();
  for mut sentence in sentences {
    while !sentence.is_empty() {
      let piece = if sentence.len() <= MAX_TOKENS {
        std::mem::take(&mut sentence)
      } else {
        match sentence[..=MAX_TOKENS].iter().rposition(|id| *id == space) {
          Some(at) if at > 0 => {
            let rest = sentence.split_off(at + 1);
            sentence.pop();
            std::mem::replace(&mut sentence, rest)
          }
          Some(_) | None => {
            let rest = sentence.split_off(MAX_TOKENS);
            std::mem::replace(&mut sentence, rest)
          }
        }
      };
      if !current.is_empty() && current.len() + 1 + piece.len() > MAX_TOKENS {
        chunks.push(std::mem::take(&mut current));
      }
      if !current.is_empty() {
        current.push(space);
      }
      current.extend(piece);
    }
  }
  if !current.is_empty() {
    chunks.push(current);
  }
  chunks
}

#[cfg(test)]
#[path = "kokoro_tests.rs"]
mod tests;
