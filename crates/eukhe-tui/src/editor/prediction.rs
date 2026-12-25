use std::collections::{BTreeMap, HashMap};
use std::ops::Bound::{Excluded, Unbounded};
use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};

use super::{Editor, MAX_HISTORY};

#[derive(Default)]
pub(super) struct Predictions {
  message: Option<String>,
  word: Option<String>,
  words: BTreeMap<String, Vec<Occurrence>>,
  prompt: usize,
}

/// The byte offset points into the original history entry. Numbering entries
/// from oldest to newest keeps these references stable as history advances.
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
  /// Enable inline prose in the chat composer, independently of command menus.
  pub fn enable_predictions(&mut self) {
    if self.predictions.is_some() {
      return;
    }
    let mut predictions = Predictions::default();
    for prompt in self.history.iter().rev() {
      predictions.remember(prompt, None);
    }
    self.predictions = Some(predictions);
    self.refresh_prediction();
  }

  /// Offer a follow-up for an empty prompt or the exact prefix already typed.
  pub fn set_prediction(&mut self, prediction: Option<String>) {
    if let Some(predictions) = &mut self.predictions {
      predictions.message = prediction.filter(|text| !text.contains('\n') && prose(text));
    }
  }

  /// Hide the visible suggestion, including any word it was covering. An
  /// edit may offer another word, but the dismissed follow-up stays gone.
  pub fn dismiss_prediction(&mut self) -> bool {
    let visible = self.prediction_hint().is_some();
    if let Some(predictions) = self.predictions.as_mut().filter(|_| visible) {
      predictions.message = None;
      predictions.word = None;
    }
    visible
  }

  pub(super) fn prediction_hint(&self) -> Option<&str> {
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
      if let Some(suffix) = message.strip_prefix(line) {
        return (!suffix.is_empty()).then_some(suffix);
      }
    }
    predictions.word.as_deref()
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
    self.word = self.word_suffix(draft, history);
  }

  fn word_suffix(&self, draft: &str, history: &[String]) -> Option<String> {
    let typed = draft.rsplit([' ', '\n']).next()?;
    if typed.chars().nth(1).is_none() || !typed.chars().all(letter) || !prose(draft) {
      return None;
    }
    let folded = draft.to_lowercase();
    let prefix = folded.rsplit([' ', '\n']).next()?;
    let before = &folded[..folded.len() - prefix.len()];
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
    let suffix = &word[prefix.len()..];
    Some(if typed.chars().all(char::is_uppercase) {
      suffix.to_uppercase()
    } else {
      suffix.to_owned()
    })
  }
}

impl Rank {
  fn record(&mut self, before: &str, source: &str, hit: Occurrence) {
    let context = before
      .split_whitespace()
      .rev()
      .zip(source.split_whitespace().rev())
      .take(2)
      .take_while(|(a, b)| a.chars().eq(b.chars().flat_map(char::to_lowercase)))
      .count();
    self.context = self.context.max(context);
    self.frequency += 1;
    self.latest = hit;
  }
}

fn letter(c: char) -> bool {
  c.is_alphabetic() || c.general_category_group() == GeneralCategoryGroup::Mark
}

/// Bound work even for expanded pastes. Only learn from prose as a whole:
/// splitting code, paths or credentials into words can expose their pieces.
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
  ];
  text.len() <= 2048
    && text.trim_start().starts_with(char::is_alphabetic)
    && words(text).all(|(_, word)| {
      (!word.is_ascii() || word.len() <= 32)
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
#[path = "prediction_tests.rs"]
mod tests;
