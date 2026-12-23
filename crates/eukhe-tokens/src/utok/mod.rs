mod bpe;
mod claude;
mod jev;
mod pretoken;
mod scan;
mod tables;
mod ucd;
mod utf;
use self::utf::Utf;

/// A tokenizer family. Copy-cheap; all state is in lazily-initialized
/// process-wide tables (first use pays one zstd decode of ~0.5–1 MB).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Encoding {
  /// GPT-4o / o1 / GPT-5 (`OpenAI` default).
  O200kBase,
  /// GPT-3.5 / GPT-4 / older `OpenAI`.
  Cl100kBase,
  /// Claude 3 through Opus 4.6 (and every non-opus Claude < 5).
  ClaudeV3,
  /// Claude Opus 4.7–4.9.
  ClaudeV47,
  /// Claude Opus 5+.
  ClaudeV5,
  /// Claude Sonnet/Fable 5+ (non-opus 5-series frame variant).
  ClaudeV5Sonnet,
  /// Qwen 3.5 / 3.6 / 3.8 (248,044-token vocabulary, NFC input).
  Qwen3,
  /// `DeepSeek` V3 / V3.1 / V3.2 / R1 / V4 (identical base BPE).
  DeepSeekV3,
  /// Kimi K2 / K2.5 / K3 (163,584-token base vocabulary).
  KimiK2,
  /// GLM-5 (154,820-token vocabulary; ID-preserving superset of GLM-4.x).
  Glm5,
  /// `TypeSafe` Jev 1.13 `state` input tokens (measured reconstruction).
  Jev,
}

impl Encoding {
  /// Exact content token count of `text` (no specials, no message frame).
  #[must_use]
  pub fn count(self, text: &str) -> u32 {
    self.count_in(text)
  }

  /// Token ids for `text`.
  ///
  /// `None` for the Claude families and Jev: both are reconstructed from
  /// counts, not boundaries, so no id sequence exists.
  #[must_use]
  pub fn encode(self, text: &str) -> Option<Vec<u32>> {
    self.encode_in(text)
  }

  /// [`Self::count`] in any UTF flavor.
  pub(crate) fn count_in<T: Utf + ?Sized>(self, text: &T) -> u32 {
    match tables::engine_for(self) {
      tables::Engine::Bpe(encoding) => encoding.count(text.units()),
      tables::Engine::Claude(family) => claude::content_token_count(text.units(), family),
      tables::Engine::Jev => jev::content_token_count(text.units()),
    }
  }

  /// [`Self::encode`] in any UTF flavor.
  pub(crate) fn encode_in<T: Utf + ?Sized>(self, text: &T) -> Option<Vec<u32>> {
    match tables::engine_for(self) {
      tables::Engine::Bpe(encoding) => Some(encoding.encode(text.units())),
      tables::Engine::Claude(_) | tables::Engine::Jev => None,
    }
  }
}

#[cfg(test)]
#[allow(
  clippy::cast_possible_truncation,
  reason = "test PRNG output and fixture ids narrow on purpose"
)]
#[path = "tests"]
mod tests {
  #[path = "claude.rs"]
  mod claude;
  #[path = "deepseek.rs"]
  mod deepseek;
  #[path = "glm.rs"]
  mod glm;
  #[path = "jev.rs"]
  mod jev;
  #[path = "kimi.rs"]
  mod kimi;
  #[path = "openai.rs"]
  mod openai;
  #[path = "qwen.rs"]
  mod qwen;
  #[path = "rank_table.rs"]
  mod rank_table;
  #[path = "support.rs"]
  pub(crate) mod support;
  #[path = "throughput.rs"]
  mod throughput;
}
