use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ops::Bound::{Excluded, Unbounded};
use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};
use unicode_segmentation::UnicodeSegmentation;

use super::{Editor, MAX_HISTORY};

mod vocabulary;

enum Completion {
  History { index: usize, offset: usize },
  Word(Cow<'static, str>),
}

#[derive(Default)]
pub(super) struct Predictions {
  message: Option<String>,
  completion: Option<Completion>,
  prompt_lines: VecDeque<usize>,
  words: BTreeMap<String, Vec<Occurrence>>,
  prompt: usize,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Occurrence {
  prompt: usize,
  offset: usize,
}

#[derive(Default, PartialEq, Eq, PartialOrd, Ord)]
struct Rank {
  context: usize,
  in_draft: bool,
  frequency: usize,
  latest: Occurrence,
}

impl Editor {
  pub(crate) fn prompt() -> Self {
    let mut editor = Self::new();
    editor.enable_predictions();
    editor
  }

  pub(crate) fn restore_prompt_history<'a>(&mut self, newest: impl Iterator<Item = &'a str>) {
    let mut newest = newest.peekable();
    if self.history.is_empty() && newest.peek().is_none() {
      return;
    }
    self.clear_history();
    self.history.extend(
      newest
        .take(MAX_HISTORY)
        .map(str::trim)
        .filter(|text| prose(text))
        .map(str::to_owned),
    );
    self.history.dedup();
    self.index_history();
  }

  pub fn enable_predictions(&mut self) {
    if self.predictions.is_some() {
      return;
    }
    self.index_history();
  }

  fn index_history(&mut self) {
    let mut predictions = Predictions::default();
    for prompt in self.history.iter().rev() {
      predictions.remember(prompt, None);
    }
    self.predictions = Some(predictions);
    self.refresh_prediction();
  }

  pub fn set_prediction(&mut self, prediction: Option<String>) {
    if let Some(predictions) = &mut self.predictions {
      predictions.message = prediction.filter(|text| !text.contains('\n') && prose(text));
    }
  }

  pub fn dismiss_prediction(&mut self) -> bool {
    let visible = self.prediction_hint().is_some();
    if let Some(predictions) = self.predictions.as_mut().filter(|_| visible) {
      predictions.message = None;
      predictions.completion = None;
    }
    visible
  }

  pub(crate) fn prediction_hint(&self) -> Option<&str> {
    let predictions = self.predictions.as_ref()?;
    if self.is_showing_autocomplete()
      || self.has_pending_autocomplete()
      || self.has_selection()
      || self.is_history_navigation_active()
      || !self.is_cursor_at_end()
    {
      return None;
    }
    if let ([line], Some(message)) = (self.lines.as_slice(), &predictions.message) {
      if message.starts_with(line) {
        return suffix(message, line.len());
      }
    }
    match predictions.completion.as_ref()? {
      Completion::History { index, offset } => Some(&self.history[*index][*offset..]),
      Completion::Word(word) => Some(word),
    }
  }

  pub(super) fn accept_prediction(&mut self) -> bool {
    let Some(suffix) = self.prediction_hint().map(str::to_owned) else {
      return false;
    };
    self.insert_text_at_cursor(&suffix);
    true
  }

  pub(super) fn refresh_prediction(&mut self) {
    if let Some(predictions) = &mut self.predictions {
      match self.lines.as_slice() {
        [line] => predictions.update(line, &self.history),
        lines => predictions.update(&lines.join("\n"), &self.history),
      }
    }
  }
}

impl Predictions {
  pub(super) fn remember(&mut self, prompt: &str, expired: Option<&str>) {
    self.prompt += 1;
    if self
      .prompt_lines
      .back()
      .is_some_and(|id| self.prompt - id >= MAX_HISTORY)
    {
      self.prompt_lines.pop_back();
    }
    if let Some(old) = expired.filter(|old| prose(old)) {
      for (_, word) in words(old) {
        let key = word.to_lowercase();
        if let Some(hits) = self.words.get_mut(&key) {
          hits.retain(|hit| self.prompt - hit.prompt < MAX_HISTORY);
          if hits.is_empty() {
            self.words.remove(&key);
          }
        }
      }
    }
    if prose(prompt) {
      if !prompt.contains('\n') {
        self.prompt_lines.push_front(self.prompt);
      }
      for (offset, word) in words(prompt) {
        let hit = Occurrence {
          prompt: self.prompt,
          offset,
        };
        self.words.entry(word.to_lowercase()).or_default().push(hit);
      }
    }
  }

  pub(super) fn update(&mut self, draft: &str, history: &[String]) {
    self.completion = self.predict(draft, history);
  }

  fn predict(&self, draft: &str, history: &[String]) -> Option<Completion> {
    if draft.chars().nth(1).is_none() || !prose(draft) {
      return None;
    }
    let uppercase = draft.chars().all(char::is_uppercase);
    if !draft.contains('\n') {
      for &id in &self.prompt_lines {
        let index = self.prompt - id;
        let prompt = &history[index];
        let Some(offset) = prefix_end(prompt, draft, uppercase) else {
          continue;
        };
        if suffix(prompt, offset).is_some() {
          return Some(Completion::History { index, offset });
        }
      }
      if let Some(completion) = self.phrase(draft, history) {
        return Some(completion);
      }
    }
    let typed = draft.rsplit([' ', '\n']).next()?;
    if !typed.chars().all(letter) {
      return None;
    }
    let folded = if draft.is_ascii() && !draft.bytes().any(|byte| byte.is_ascii_uppercase()) {
      Cow::Borrowed(draft)
    } else {
      Cow::Owned(draft.to_lowercase())
    };
    let prefix = folded.rsplit([' ', '\n']).next()?;
    let before = &folded[..folded.len() - prefix.len()];
    let short = typed.chars().nth(1).is_none();
    let word = if let Some(word) = vocabulary::continuation(before, prefix) {
      Cow::Borrowed(word)
    } else if short {
      return None;
    } else if let Some(word) = self.word_suffix(before, prefix, history) {
      Cow::Owned(word)
    } else {
      Cow::Borrowed(vocabulary::suffix(before, prefix).filter(|word| !word.is_empty())?)
    };
    Some(Completion::Word(
      if !short && typed.chars().all(char::is_uppercase) {
        Cow::Owned(word.to_uppercase())
      } else {
        word
      },
    ))
  }

  fn phrase(&self, draft: &str, history: &[String]) -> Option<Completion> {
    let (before, typed) = draft.rsplit_once(' ')?;
    let mut previous = before.rsplit(' ');
    let last = previous.next()?;
    let last_start = before.len() - last.len();
    let pair = previous
      .next()
      .map(|word| (word, last_start - 1 - word.len()));
    let strong = last.chars().nth(3).is_some()
      || typed.chars().nth(1).is_some()
      || vocabulary::starts_phrase(last);
    for (anchor, start) in pair.into_iter().chain(strong.then_some((last, last_start))) {
      let Some(hits) = self.words.get(&anchor.to_lowercase()) else {
        continue;
      };
      for hit in hits.iter().rev() {
        let index = self.prompt - hit.prompt;
        let prompt = &history[index];
        let Some(end) = prefix_end(&prompt[hit.offset..], &draft[start..], false) else {
          continue;
        };
        let offset = hit.offset + end;
        if !prompt.contains('\n') && suffix(prompt, offset).is_some() {
          return Some(Completion::History { index, offset });
        }
      }
    }
    None
  }

  fn word_suffix(&self, before: &str, prefix: &str, history: &[String]) -> Option<String> {
    let mut scores = HashMap::<&str, Rank>::new();
    for (word, hits) in self.words.range::<str, _>((Excluded(prefix), Unbounded)) {
      if !word.starts_with(prefix) {
        break;
      }
      let score = scores.entry(word).or_default();
      for &hit in hits {
        let source = &history[self.prompt - hit.prompt];
        score.record(before, &source[..hit.offset], hit);
      }
    }
    for (offset, word) in words(before) {
      if word.len() > prefix.len() && word.starts_with(prefix) {
        let score = scores.entry(word).or_default();
        score.in_draft = true;
        let hit = Occurrence {
          prompt: self.prompt + 1,
          offset,
        };
        score.record(before, &before[..offset], hit);
      }
    }
    let (word, _) = scores.into_iter().max_by(|a, b| a.1.cmp(&b.1))?;
    suffix(word, prefix.len()).map(str::to_owned)
  }
}

impl Rank {
  fn record(&mut self, before: &str, source: &str, hit: Occurrence) {
    self.context = self.context.max(context(before, source));
    self.frequency += 1;
    self.latest = hit;
  }
}

fn context(before: &str, source: &str) -> usize {
  before
    .split_whitespace()
    .rev()
    .zip(source.split_whitespace().rev())
    .take(2)
    .take_while(|(a, b)| a.chars().eq(b.chars().flat_map(char::to_lowercase)))
    .count()
}

fn prefix_end(prompt: &str, draft: &str, uppercase: bool) -> Option<usize> {
  if prompt.starts_with(draft) {
    return Some(draft.len());
  }
  if uppercase {
    return None;
  }
  let mut remaining = prompt.chars();
  for typed in draft.chars() {
    let original = remaining.next()?;
    if original != typed && !original.to_lowercase().eq(typed.to_lowercase()) {
      return None;
    }
  }
  Some(prompt.len() - remaining.as_str().len())
}

fn suffix(text: &str, offset: usize) -> Option<&str> {
  (offset < text.len()
    && (text.is_ascii()
      || text
        .grapheme_indices(true)
        .any(|(start, _)| start == offset)))
  .then(|| &text[offset..])
}

fn letter(c: char) -> bool {
  c.is_alphabetic() || c.general_category_group() == GeneralCategoryGroup::Mark
}

fn prose(text: &str) -> bool {
  const SENSITIVE: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "secret",
    "token",
    "key",
    "apikey",
    "bearer",
    "passcode",
    "credential",
    "credentials",
    "authorization",
    "cookie",
    "mnemonic",
    "pin",
    "otp",
    "accesstoken",
    "clientsecret",
    "privatekey",
    "accesskey",
    "bearertoken",
    "authtoken",
  ];
  text.len() <= 2048
    && text.trim_start().starts_with(char::is_alphabetic)
    && words(text).all(|(_, word)| {
      let word = word.trim_matches(['\'', '’']);
      (!word.is_ascii() || word.len() <= 24)
        && word.chars().all(|c| letter(c) || matches!(c, '\'' | '’'))
        && !SENSITIVE
          .iter()
          .any(|label| word.eq_ignore_ascii_case(label))
    })
}

fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
  let mut offset = 0;
  text.split_inclusive([' ', '\n']).filter_map(move |part| {
    let start = offset;
    offset += part.len();
    let word = part.trim_end_matches([
      ' ', '\n', '.', ',', '?', '!', ':', ';', '…', '。', '，', '？', '！',
    ]);
    (!word.is_empty()).then_some((start, word))
  })
}

#[cfg(test)]
mod tests;
