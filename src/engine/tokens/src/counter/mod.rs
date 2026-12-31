mod view;

use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use rayon::prelude::*;

use crate::{
  Encoding, ImageTokenization, ModelRef, ModelTokenizer, ThinkingReplayTokens, base64_image_size,
  batch::parallel_batch, billed_image_tokens, policy::pricing, resolve_model_tokenizer,
};

pub use view::{AssistantTurn, MessageParts, Part, ai_assistant, ai_blocks};

const CACHE_GENERATION: usize = 65_536;

#[derive(Debug, PartialEq, Eq, Hash)]
struct Reader<'a> {
  api: Cow<'a, str>,
  provider: Cow<'a, str>,
  id: Cow<'a, str>,
}

impl Reader<'_> {
  fn reads_natively(&self, turn: &AssistantTurn<'_>) -> bool {
    turn.api == self.api && turn.provider == self.provider && turn.model == self.id
  }

  fn replays_responses_items(&self) -> bool {
    matches!(
      self.api.as_ref(),
      "openai-responses" | "openai-codex-responses" | "azure-openai-responses"
    )
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenBudgetCheck {
  pub fits: bool,
  pub tokens: u64,
  pub exact: bool,
}

#[derive(Default)]
struct FragmentCache {
  current: HashMap<(u64, usize), u32>,
  previous: HashMap<(u64, usize), u32>,
}

struct KeyedFragment<'a> {
  digest: u64,
  text: &'a str,
}

impl<'a> KeyedFragment<'a> {
  #[inline]
  fn new(text: &'a str) -> Self {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    Self {
      digest: hasher.finish(),
      text,
    }
  }

  fn key(&self) -> (u64, usize) {
    (self.digest, self.text.len())
  }
}

impl FragmentCache {
  fn get(&mut self, key: (u64, usize)) -> Option<u32> {
    if let Some(tokens) = self.current.get(&key) {
      return Some(*tokens);
    }
    let tokens = self.previous.remove(&key)?;
    self.insert(key, tokens);
    Some(tokens)
  }

  fn insert(&mut self, key: (u64, usize), tokens: u32) {
    if self.current.len() >= CACHE_GENERATION {
      self.previous = std::mem::take(&mut self.current);
    }
    self.current.insert(key, tokens);
  }
}

pub struct Tokenizer {
  encoding: Encoding,
  image_rule: Option<ImageTokenization>,
  thinking_replay: ThinkingReplayTokens,
  reader: Option<Arc<Reader<'static>>>,
  cache: Mutex<FragmentCache>,
}

impl std::fmt::Debug for Tokenizer {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter
      .debug_struct("Tokenizer")
      .field("encoding", &self.encoding)
      .field("image_rule", &self.image_rule)
      .field("thinking_replay", &self.thinking_replay)
      .field("reader", &self.reader)
      .finish_non_exhaustive()
  }
}

type Readers = HashMap<Arc<Reader<'static>>, Arc<Tokenizer>>;

static TOKENIZERS: LazyLock<Mutex<Readers>> = LazyLock::new(|| Mutex::new(HashMap::new()));

impl Tokenizer {
  #[must_use]
  pub fn for_model(model: ModelRef<'_>) -> Arc<Tokenizer> {
    let reader = Reader {
      api: Cow::Borrowed(model.api),
      provider: Cow::Borrowed(model.provider),
      id: Cow::Borrowed(model.id),
    };
    let mut tokenizers = TOKENIZERS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(tokenizer) = tokenizers.get(&reader) {
      return Arc::clone(tokenizer);
    }
    let reader = Arc::new(Reader {
      api: Cow::Owned(model.api.to_owned()),
      provider: Cow::Owned(model.provider.to_owned()),
      id: Cow::Owned(model.id.to_owned()),
    });
    let encoding = resolve_model_tokenizer(model.id, model.provider)
      .map_or(Encoding::O200kBase, ModelTokenizer::encoding);
    let (image_rule, thinking_replay) = pricing(model);
    let tokenizer = Arc::new(Tokenizer {
      encoding,
      image_rule,
      thinking_replay,
      reader: Some(Arc::clone(&reader)),
      cache: Mutex::new(FragmentCache::default()),
    });
    tokenizers.insert(reader, Arc::clone(&tokenizer));
    tokenizer
  }

  #[must_use]
  pub fn unknown_model() -> Arc<Tokenizer> {
    static UNKNOWN: LazyLock<Arc<Tokenizer>> = LazyLock::new(|| {
      Arc::new(Tokenizer {
        encoding: Encoding::O200kBase,
        image_rule: None,
        thinking_replay: ThinkingReplayTokens::Signature,
        reader: None,
        cache: Mutex::new(FragmentCache::default()),
      })
    });
    Arc::clone(&UNKNOWN)
  }

  #[must_use]
  pub fn encoding(&self) -> Encoding {
    self.encoding
  }

  #[must_use]
  pub fn count_text(&self, text: &str) -> u64 {
    if text.is_empty() {
      return 0;
    }
    let key = KeyedFragment::new(text).key();
    let cached = self
      .cache
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .get(key);
    if let Some(tokens) = cached {
      return u64::from(tokens);
    }
    let tokens = self.encoding.count(text);
    self
      .cache
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(key, tokens);
    u64::from(tokens)
  }

  #[must_use]
  pub fn count_fragments<S: AsRef<str>>(&self, fragments: &[S]) -> u64 {
    let mut measure = Measure::default();
    for fragment in fragments {
      measure.text(fragment.as_ref());
    }
    measure.total(self)
  }

  fn count_batch(&self, mut misses: Vec<KeyedFragment<'_>>) -> u64 {
    let mut total = 0;
    {
      let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
      misses.retain(|fragment| {
        if let Some(tokens) = cache.get(fragment.key()) {
          total += u64::from(tokens);
          return false;
        }
        true
      });
    }
    if misses.is_empty() {
      return total;
    }
    let lengths = misses.iter().map(|fragment| fragment.text.len());
    let counted: Vec<u32> = if parallel_batch(self.encoding, lengths) {
      misses
        .par_iter()
        .map(|fragment| self.encoding.count(fragment.text))
        .collect()
    } else {
      misses
        .iter()
        .map(|fragment| self.encoding.count(fragment.text))
        .collect()
    };
    let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
    for (fragment, tokens) in misses.iter().zip(&counted) {
      cache.insert(fragment.key(), *tokens);
      total += u64::from(*tokens);
    }
    total
  }

  #[must_use]
  pub fn check_token_budget<S: AsRef<str>>(
    &self,
    fragments: &[S],
    budget: u64,
  ) -> TokenBudgetCheck {
    let bound: u64 = fragments
      .iter()
      .map(|fragment| fragment.as_ref().len() as u64)
      .sum();
    if bound <= budget {
      return TokenBudgetCheck {
        fits: true,
        tokens: bound,
        exact: false,
      };
    }
    let tokens = self.count_fragments(fragments);
    TokenBudgetCheck {
      fits: tokens <= budget,
      tokens,
      exact: true,
    }
  }

  #[must_use]
  pub fn image_tokens(&self, base64: &str) -> u64 {
    billed_image_tokens(base64_image_size(base64), None, self.image_rule.as_ref())
  }

  #[must_use]
  pub fn count_message(&self, message: &MessageParts<'_>) -> u64 {
    match message {
      MessageParts::Plain(parts) => self.count_parts(parts),
      MessageParts::Assistant(turn) => self.count_assistant(turn),
    }
  }

  #[must_use]
  pub fn count_parts(&self, parts: &[Part<'_>]) -> u64 {
    let mut measure = Measure::default();
    for part in parts {
      measure.part(self, part);
    }
    measure.total(self)
  }

  fn count_assistant(&self, turn: &AssistantTurn<'_>) -> u64 {
    if turn.dropped {
      return 0;
    }
    let native = self
      .reader
      .as_ref()
      .is_none_or(|reader| reader.reads_natively(turn));
    let responses_items = self
      .reader
      .as_deref()
      .is_some_and(Reader::replays_responses_items);
    let signatures_priced = self.thinking_replay == ThinkingReplayTokens::Signature;
    let mut measure = Measure::default();
    let mut signed_reasoning = false;
    let mut responses_reasoning = false;
    for part in &turn.parts {
      match part {
        Part::Thinking {
          text,
          signature,
          redacted,
        } => {
          if !*redacted && (native || !text.trim().is_empty()) {
            measure.text(text);
          }
          if !native {
            continue;
          }
          let Some(signature) = signature.filter(|signature| !signature.is_empty()) else {
            continue;
          };
          if !signatures_priced {
            signed_reasoning = true;
            continue;
          }
          if responses_items && turn.reasoning.is_some() && is_reasoning_item(signature) {
            responses_reasoning = true;
          } else {
            measure.text(signature);
          }
        }
        Part::Text(_) | Part::Image(_) | Part::ToolCall { .. } => {
          measure.part(self, part);
        }
      }
    }
    if responses_reasoning {
      measure.extra += turn.reasoning.unwrap_or(0);
    }
    let visible = measure.total(self);
    if signed_reasoning {
      return visible.max(turn.output);
    }
    visible
  }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum SignatureKind {
  Reasoning,
  #[serde(other)]
  Other,
}

#[derive(serde::Deserialize)]
struct SignatureItem {
  #[serde(rename = "type")]
  kind: Option<SignatureKind>,
}

fn is_reasoning_item(signature: &str) -> bool {
  serde_json::from_str::<SignatureItem>(signature)
    .is_ok_and(|item| matches!(item.kind, Some(SignatureKind::Reasoning)))
}

#[derive(Default)]
enum Fragments<'a> {
  #[default]
  Empty,
  One(&'a str),
  Batch(Vec<KeyedFragment<'a>>),
}

#[derive(Default)]
struct Measure<'a> {
  fragments: Fragments<'a>,
  extra: u64,
}

impl<'a> Measure<'a> {
  #[inline]
  fn text(&mut self, text: &'a str) {
    if text.is_empty() {
      return;
    }
    match &mut self.fragments {
      Fragments::Empty => self.fragments = Fragments::One(text),
      Fragments::One(first) => {
        self.fragments =
          Fragments::Batch(vec![KeyedFragment::new(first), KeyedFragment::new(text)]);
      }
      Fragments::Batch(batch) => batch.push(KeyedFragment::new(text)),
    }
  }

  fn part(&mut self, tokenizer: &Tokenizer, part: &'a Part<'_>) {
    match part {
      Part::Text(text) | Part::Thinking { text, .. } => self.text(text),
      Part::Image(data) => self.extra += tokenizer.image_tokens(data),
      Part::ToolCall { name, arguments } => {
        self.text(name);
        self.text(arguments);
      }
    }
  }

  #[inline]
  fn total(self, tokenizer: &Tokenizer) -> u64 {
    self.extra
      + match self.fragments {
        Fragments::Empty => 0,
        Fragments::One(text) => tokenizer.count_text(text),
        Fragments::Batch(batch) => tokenizer.count_batch(batch),
      }
  }
}

#[cfg(test)]
mod tests;
