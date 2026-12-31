mod bpe;
mod claude;
#[cfg(test)]
mod compile;
mod index;
mod jev;
mod pretoken;
mod scan;
mod tables;
mod ucd;
mod utf;
use self::utf::Utf;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Encoding {
  O200kBase,
  Cl100kBase,
  ClaudeV3,
  ClaudeV47,
  ClaudeV5,
  ClaudeV5Sonnet,
  Qwen3,
  DeepSeekV3,
  KimiK2,
  Glm5,
  Jev,
}

impl Encoding {
  #[must_use]
  pub fn count(self, text: &str) -> u32 {
    self.count_in(text)
  }

  #[must_use]
  pub fn encode(self, text: &str) -> Option<Vec<u32>> {
    self.encode_in(text)
  }

  pub(crate) fn count_in<T: Utf + ?Sized>(self, text: &T) -> u32 {
    match tables::engine_for(self) {
      tables::Engine::Bpe(encoding) => encoding.count(text.units()),
      tables::Engine::Claude(family) => claude::content_token_count(text.units(), family),
      tables::Engine::Jev => jev::content_token_count(text.units()),
    }
  }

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
