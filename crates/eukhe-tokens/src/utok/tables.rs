use std::sync::LazyLock;

use crate::utok::{
  Encoding,
  bpe::{BpeEncoding, RankTable},
  claude::Family,
  pretoken::Splitter,
};

pub(super) enum Engine {
  Bpe(&'static BpeEncoding),
  Claude(Family),
  Jev,
}

static O200K_BASE: LazyLock<BpeEncoding> = LazyLock::new(|| BpeEncoding {
  table: RankTable::parse(include_bytes!("../../data/o200k_base.bin.zst")),
  splitter: Splitter::O200k,
  nfc: false,
  ignore_merges: false,
});

static CL100K_BASE: LazyLock<BpeEncoding> = LazyLock::new(|| BpeEncoding {
  table: RankTable::parse(include_bytes!("../../data/cl100k_base.bin.zst")),
  splitter: Splitter::Cl100k,
  nfc: false,
  ignore_merges: false,
});

/// Reference regex, kept as the scanner's dev/test differential oracle
/// (see `scan::qwen` tests).
#[cfg(test)]
pub(crate) const QWEN3_PATTERN: &str = r"(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\r\n\p{L}\p{N}]?[\p{L}\p{M}]+|\p{N}| ?[^\s\p{L}\p{M}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+";

static QWEN3: LazyLock<BpeEncoding> = LazyLock::new(|| BpeEncoding {
  table: RankTable::parse(include_bytes!("../../data/qwen3.bin.zst")),
  splitter: Splitter::Qwen,
  nfc: true,
  ignore_merges: false,
});

// Stage patterns kept as the dev/test differential reference for the
// scanner (`scan::deepseek`).
#[cfg(test)]
pub(crate) const DEEPSEEK_STAGE_DIGITS: &str = r"\p{N}{1,3}";
#[cfg(test)]
pub(crate) const DEEPSEEK_STAGE_CJK: &str = r"[一-龥぀-ゟ゠-ヿ]+";
#[cfg(test)]
pub(crate) const DEEPSEEK_STAGE_MAIN: &str = concat!(
  r##"[!"#$%&'()*+,\-./:;<=>?@\[\\\]^_`{|}~][A-Za-z]+"##,
  r"|[^\r\n\p{L}\p{P}\p{S}]?[\p{L}\p{M}]+",
  r"| ?[\p{P}\p{S}]+[\r\n]*",
  r"|\s*[\r\n]+",
  r"|\s+(?!\S)",
  r"|\s+",
);

static DEEPSEEK3: LazyLock<BpeEncoding> = LazyLock::new(|| BpeEncoding {
  table: RankTable::parse(include_bytes!("../../data/deepseek3.bin.zst")),
  splitter: Splitter::DeepSeek,
  nfc: false,
  ignore_merges: false,
});

#[cfg(test)]
pub(crate) const KIMI_K2_PATTERN: &str = concat!(
  r"[\p{Han}]+",
  r"|[^\r\n\p{L}\p{N}]?[\p{Lu}\p{Lt}\p{Lm}\p{Lo}\p{M}&&[^\p{Han}]]*[\p{Ll}\p{Lm}\p{Lo}\p{M}&&[^\p{Han}]]+(?i:'s|'t|'re|'ve|'m|'ll|'d)?",
  r"|[^\r\n\p{L}\p{N}]?[\p{Lu}\p{Lt}\p{Lm}\p{Lo}\p{M}&&[^\p{Han}]]+[\p{Ll}\p{Lm}\p{Lo}\p{M}&&[^\p{Han}]]*(?i:'s|'t|'re|'ve|'m|'ll|'d)?",
  r"|\p{N}{1,3}",
  r"| ?[^\s\p{L}\p{N}]+[\r\n]*",
  r"|\s*[\r\n]+",
  r"|\s+(?!\S)",
  r"|\s+",
);

static KIMI_K2: LazyLock<BpeEncoding> = LazyLock::new(|| BpeEncoding {
  table: RankTable::parse(include_bytes!("../../data/kimi_k2.bin.zst")),
  splitter: Splitter::Kimi,
  nfc: false,
  ignore_merges: false,
});

/// Reference regex, kept as the dev/test differential oracle for the
/// cl100k-scanner alias.
#[cfg(test)]
pub(crate) const GLM5_PATTERN: &str = r"(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\r\n\p{L}\p{N}]?\p{L}+|\p{N}{1,3}| ?[^\s\p{L}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+";

static GLM5: LazyLock<BpeEncoding> = LazyLock::new(|| BpeEncoding {
  table: RankTable::parse(include_bytes!("../../data/glm5.bin.zst")),
  splitter: Splitter::Cl100k,
  nfc: false,
  ignore_merges: true,
});

/// Resolve the tokenizer engine for an encoding.
pub(super) fn engine_for(enc: Encoding) -> Engine {
  match enc {
    Encoding::O200kBase => Engine::Bpe(&O200K_BASE),
    Encoding::Cl100kBase => Engine::Bpe(&CL100K_BASE),
    Encoding::Qwen3 => Engine::Bpe(&QWEN3),
    Encoding::DeepSeekV3 => Engine::Bpe(&DEEPSEEK3),
    Encoding::KimiK2 => Engine::Bpe(&KIMI_K2),
    Encoding::Glm5 => Engine::Bpe(&GLM5),
    Encoding::ClaudeV3 => Engine::Claude(Family::V3),
    Encoding::ClaudeV47 => Engine::Claude(Family::V47),
    Encoding::ClaudeV5 => Engine::Claude(Family::V5),
    Encoding::ClaudeV5Sonnet => Engine::Claude(Family::V5Sonnet),
    Encoding::Jev => Engine::Jev,
  }
}

#[cfg(test)]
#[allow(
  clippy::cast_possible_truncation,
  reason = "test PRNG output and fixture ids narrow on purpose"
)]
mod glm_scan_tests {

  use super::GLM5_PATTERN;
  use crate::utok::pretoken::Splitter;
  use crate::utok::tests::support::random_strings;

  #[test]
  fn glm_cl100k_alias_matches_reference_regex() {
    let reference = Splitter::new(&[GLM5_PATTERN]);
    let scanner = Splitter::Cl100k;
    let corpus: Vec<String> =
      serde_json::from_str(include_str!("../../fixtures/corpus.json")).unwrap();
    let fixture: serde_json::Value =
      serde_json::from_str(include_str!("../../fixtures/glm5.json")).unwrap();
    let fixture_texts: Vec<String> = fixture["cases"]
      .as_array()
      .unwrap()
      .iter()
      .map(|c| c["text"].as_str().unwrap().to_string())
      .collect();
    let texts: Vec<String> = corpus
      .into_iter()
      .chain(fixture_texts)
      .chain(random_strings(0x61c8_8646, 400))
      .collect();
    for text in &texts {
      assert_eq!(
        scanner.split(text),
        reference.split(text),
        "piece boundaries diverge on {text:?}"
      );
    }
  }
}
