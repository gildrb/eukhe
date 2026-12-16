//! Which embedded tokenizer a model reads with, by model id and provider.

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
    let revision = identity.revision;
    match identity.family {
        Some("opus") if revision >= Some([5, 0, 0]) => ModelTokenizer::ClaudeV5,
        Some("opus") if revision >= Some([4, 7, 0]) => ModelTokenizer::ClaudeV47,
        Some("sonnet" | "fable" | "mythos") if revision >= Some([5, 0, 0]) => {
            ModelTokenizer::ClaudeV5Sonnet
        }
        // Haiku 5.5 moved to the post-4.7 tokenizer (~30% more tokens than
        // Haiku 4.5). No Haiku-measured vocabulary is embedded; Sonnet 5's
        // is the nearest.
        Some("haiku") if revision >= Some([5, 5, 0]) => ModelTokenizer::ClaudeV5Sonnet,
        _ => ModelTokenizer::ClaudeV3,
    }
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

fn resolve_uncached(model_id: &str, provider: &str) -> Option<ModelTokenizer> {
    // Provider-scoped identity overrides (e.g. Yolo-Auto's `yolo` alias for
    // Qwen3.8 Flash) only apply when the provider is known; bare ids stay
    // provider-agnostic so unrelated namespaces never inherit them.
    let identity = classify_model(provider, bare_of(model_id));
    let revision = identity.revision;
    // `class` is a taxonomy id from the embedded class table.
    match identity.class {
        "anthropic" => Some(claude_tokenizer(&identity)),
        "qwen" => (revision >= Some([3, 5, 0])).then_some(ModelTokenizer::Qwen3),
        "deepseek" => Some(ModelTokenizer::DeepSeekV3),
        "kimi" => Some(ModelTokenizer::KimiK2),
        "glm" => (revision >= Some([5, 0, 0])).then_some(ModelTokenizer::Glm5),
        "openai" => openai_tokenizer(&identity),
        _ => None,
    }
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
mod tests {
    use super::*;

    fn tok(model_id: &str, provider: &str) -> Option<&'static str> {
        resolve_model_tokenizer(model_id, provider).map(ModelTokenizer::name)
    }

    // Model-to-tokenizer routing cases.
    #[test]
    fn routes_only_tokenizer_generations_covered_by_embedded_vocabularies() {
        assert_eq!(tok("anthropic/claude-opus-4-7", ""), Some("claude-v47"));
        assert_eq!(tok("claude-sonnet-5", ""), Some("claude-v5-sonnet"));
        assert_eq!(tok("Qwen/Qwen3.8-27B", ""), Some("qwen3"));
        assert_eq!(tok("qwen3-32b", ""), None);
        assert_eq!(tok("deepseek-chat", ""), Some("deepseek-v3"));
        assert_eq!(tok("deepseek-r1-0528", ""), Some("deepseek-v3"));
        assert_eq!(tok("deepseek-r1-distill-qwen-32b", ""), None);
        assert_eq!(tok("moonshotai/Kimi-K3", ""), Some("kimi-k2"));
        assert_eq!(tok("moonshot-v1-128k", ""), None);
        assert_eq!(tok("glm-5.2", ""), Some("glm5"));
        assert_eq!(tok("glm-4.7", ""), None);
        assert_eq!(tok("gpt-6.1-sol", "openai-codex"), Some("o200k"));
        assert_eq!(tok("gpt-5.1-codex-max", ""), Some("o200k"));
        assert_eq!(tok("openai/gpt-5.5", "openrouter"), Some("o200k"));
        assert_eq!(tok("gpt-4-turbo", ""), Some("cl100k"));
        assert_eq!(tok("gpt-4-0613", ""), Some("cl100k"));
        assert_eq!(tok("gpt-3.5-turbo", ""), Some("cl100k"));
        assert_eq!(tok("gpt-4.1", ""), None);
        assert_eq!(tok("gpt-4o", ""), None);
        assert_eq!(tok("gpt-realtime-2.1", ""), None);
        assert_eq!(tok("openai/gpt-oss-120b", ""), None);
        assert_eq!(tok("yolo", ""), None);
        assert_eq!(tok("yolo-auto/yolo", "yolo-auto"), Some("qwen3"));
    }

    #[test]
    fn splits_claude_generations() {
        assert_eq!(tok("claude-opus-5", ""), Some("claude-v5"));
        assert_eq!(tok("claude-opus-4-6", ""), Some("claude-v3"));
        assert_eq!(tok("claude-haiku-4-5", ""), Some("claude-v3"));
        assert_eq!(tok("claude-haiku-5-5", ""), Some("claude-v5-sonnet"));
        assert_eq!(tok("claude-haiku-5", ""), Some("claude-v3"));
        assert_eq!(tok("claude-fable-5-1", ""), Some("claude-v5-sonnet"));
        assert_eq!(tok("claude-mythos-preview", ""), Some("claude-v3"));
        assert_eq!(
            tok("us.anthropic.claude-opus-4-7-v1:0", "amazon-bedrock"),
            Some("claude-v47")
        );
        assert_eq!(
            tok("claude-sonnet-5@20260101", "google-vertex"),
            Some("claude-v5-sonnet")
        );
    }

    #[test]
    fn gpt_floor_requires_a_revision_and_excludes_the_next_generation() {
        assert_eq!(tok("gpt", "openai"), None);
        assert_eq!(tok("gpt-3.4.255", "openai"), None);
        assert_eq!(tok("gpt-3.5", "openai"), Some("cl100k"));
        assert_eq!(tok("gpt-4.1", "openai"), None);
    }

    #[test]
    fn cache_keeps_provider_and_model_boundaries() {
        assert_eq!(tok("gpt-4-turbo", "p\0opaque"), Some("cl100k"));
        assert_eq!(tok("opaque\0gpt-4-turbo", "p"), None);
    }

    #[test]
    fn cached_resolution_matches_and_names_round_trip() {
        for _ in 0..2 {
            assert_eq!(tok("glm-5.2", "zai"), Some("glm5"));
        }
        for tokenizer in ModelTokenizer::ALL {
            assert_eq!(ModelTokenizer::from_name(tokenizer.name()), Some(tokenizer));
        }
        assert_eq!(ModelTokenizer::from_name("o200k_base"), None);
    }
}
