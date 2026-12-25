use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};

use crate::Encoding;

use super::taxonomy::{ModelIdentity, bare_of, classify_model};

/// An embedded tokenizer a model's text is billed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ModelTokenizer {
  ClaudeV3,
  ClaudeV47,
  ClaudeV5,
  ClaudeV5Sonnet,
  Qwen3,
  DeepSeekV3,
  KimiK2,
  Glm5,
  Cl100k,
  O200k,
}

impl ModelTokenizer {
  const ALL: [Self; 10] = [
    Self::ClaudeV3,
    Self::ClaudeV47,
    Self::ClaudeV5,
    Self::ClaudeV5Sonnet,
    Self::Qwen3,
    Self::DeepSeekV3,
    Self::KimiK2,
    Self::Glm5,
    Self::Cl100k,
    Self::O200k,
  ];

  /// Catalog name and embedded vocabulary for each tokenizer.
  const fn metadata(self) -> (&'static str, Encoding) {
    match self {
      Self::ClaudeV3 => ("claude-v3", Encoding::ClaudeV3),
      Self::ClaudeV47 => ("claude-v47", Encoding::ClaudeV47),
      Self::ClaudeV5 => ("claude-v5", Encoding::ClaudeV5),
      Self::ClaudeV5Sonnet => ("claude-v5-sonnet", Encoding::ClaudeV5Sonnet),
      Self::Qwen3 => ("qwen3", Encoding::Qwen3),
      Self::DeepSeekV3 => ("deepseek-v3", Encoding::DeepSeekV3),
      Self::KimiK2 => ("kimi-k2", Encoding::KimiK2),
      Self::Glm5 => ("glm5", Encoding::Glm5),
      Self::Cl100k => ("cl100k", Encoding::Cl100kBase),
      Self::O200k => ("o200k", Encoding::O200kBase),
    }
  }

  /// The tokenizer's catalog name (`Model.tokenizer`).
  #[must_use]
  pub const fn name(self) -> &'static str {
    self.metadata().0
  }

  /// The tokenizer whose catalog name is `name`.
  #[must_use]
  pub fn from_name(name: &str) -> Option<Self> {
    Self::ALL
      .into_iter()
      .find(|tokenizer| tokenizer.name() == name)
  }

  /// The embedded encoding this tokenizer counts with.
  #[must_use]
  pub const fn encoding(self) -> Encoding {
    self.metadata().1
  }
}

fn claude_tokenizer(identity: &ModelIdentity) -> ModelTokenizer {
  const RULES: [(&str, [u8; 3], ModelTokenizer); 6] = [
    ("opus", [5, 0, 0], ModelTokenizer::ClaudeV5),
    ("opus", [4, 7, 0], ModelTokenizer::ClaudeV47),
    ("sonnet", [5, 0, 0], ModelTokenizer::ClaudeV5Sonnet),
    ("fable", [5, 0, 0], ModelTokenizer::ClaudeV5Sonnet),
    ("mythos", [5, 0, 0], ModelTokenizer::ClaudeV5Sonnet),
    ("haiku", [5, 5, 0], ModelTokenizer::ClaudeV5Sonnet),
  ];
  let revision = identity.revision;
  identity
    .family
    .and_then(|family| {
      RULES.iter().find_map(|&(name, minimum, tokenizer)| {
        (family == name && revision >= Some(minimum)).then_some(tokenizer)
      })
    })
    .unwrap_or(ModelTokenizer::ClaudeV3)
}

/// GPT-5 and later bill text in `o200k_base`, GPT-3.5 and GPT-4 (Turbo) in
/// `cl100k_base`. GPT-4.1, GPT-4.5, gpt-4o and the o-series are `o200k`
/// too, which is the default for a model without a tokenizer.
fn openai_tokenizer(identity: &ModelIdentity) -> Option<ModelTokenizer> {
  let revision = identity.revision?;
  if revision >= [5, 0, 0] {
    return Some(ModelTokenizer::O200k);
  }
  (identity.family == Some("gpt") && ([3, 5, 0]..[4, 1, 0]).contains(&revision))
    .then_some(ModelTokenizer::Cl100k)
}

type Resolve = fn(&ModelIdentity) -> Option<ModelTokenizer>;

const RESOLVERS: [(&str, Resolve); 6] = [
  ("anthropic", |identity| Some(claude_tokenizer(identity))),
  ("qwen", |identity| {
    (identity.revision >= Some([3, 5, 0])).then_some(ModelTokenizer::Qwen3)
  }),
  ("deepseek", |_| Some(ModelTokenizer::DeepSeekV3)),
  ("kimi", |_| Some(ModelTokenizer::KimiK2)),
  ("glm", |identity| {
    (identity.revision >= Some([5, 0, 0])).then_some(ModelTokenizer::Glm5)
  }),
  ("openai", openai_tokenizer),
];

fn resolve_uncached(model_id: &str, provider: &str) -> Option<ModelTokenizer> {
  let identity = classify_model(provider, bare_of(model_id));
  RESOLVERS
    .iter()
    .find_map(|(class, resolve)| (*class == identity.class).then(|| resolve(&identity)))
    .flatten()
}

// Resolution is pure and catalog ids recur across providers and aliases.
const MAX_TOKENIZER_CACHE_ENTRIES: usize = 2048;

type CacheKey<'a> = (Cow<'a, str>, Cow<'a, str>);

static CACHE: LazyLock<Mutex<HashMap<CacheKey<'static>, Option<ModelTokenizer>>>> =
  LazyLock::new(|| Mutex::new(HashMap::with_capacity(MAX_TOKENIZER_CACHE_ENTRIES)));

/// The exact locally embedded tokenizer for a model id on `provider` (`""`
/// when unknown); `None` means the model has no embedded tokenizer and
/// counts in `o200k_base`. Catalog policy, memoized per `(provider, id)` in
/// a cache cleared whenever it reaches 2,048 entries.
#[must_use]
pub fn resolve_model_tokenizer(model_id: &str, provider: &str) -> Option<ModelTokenizer> {
  let key = (Cow::Borrowed(provider), Cow::Borrowed(model_id));
  if let Some(&cached) = CACHE
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .get(&key)
  {
    return cached;
  }
  let tokenizer = resolve_uncached(model_id, provider);
  let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
  if cache.len() == MAX_TOKENIZER_CACHE_ENTRIES {
    cache.clear();
  }
  cache.insert(
    (
      Cow::Owned(provider.to_owned()),
      Cow::Owned(model_id.to_owned()),
    ),
    tokenizer,
  );
  tokenizer
}

#[cfg(test)]
#[path = "tokenizer_tests.rs"]
mod tests;
