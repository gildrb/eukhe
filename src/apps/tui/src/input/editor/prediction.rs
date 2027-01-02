use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ops::Bound::{Excluded, Unbounded};
use std::ops::Range;

use eukhe_bend::rules::prediction::{Evidence, FollowUp, Source, Word};
use eukhe_bend::rules::prediction_order::{Comparisons, Decision};
use eukhe_bend::Error;
use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};
use unicode_segmentation::UnicodeSegmentation;

use super::{Editor, MAX_HISTORY};
use crate::interaction::interactive::ModelPrediction;

enum Offer {
  Model(ModelPrediction),
  Adjacent(usize),
}

enum Origin {
  History(usize),
  Draft(usize),
}

struct WordSpan {
  origin: Origin,
  range: Range<usize>,
  uppercase: bool,
}

enum Completion {
  FollowUp { offset: usize },
  History { index: usize, offset: usize },
  Word(WordSpan),
}

#[derive(Default)]
pub(super) struct Predictions {
  offer: Option<Offer>,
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

#[derive(Default)]
struct Rank {
  context: usize,
  in_draft: bool,
  frequency: usize,
  latest: Occurrence,
}

impl Editor {
  pub(crate) fn is_prompt_prose(text: &str) -> bool {
    prose(text)
  }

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

  pub(crate) fn offer_model(&mut self, reply: ModelPrediction) {
    self.offer(valid_line(reply.as_str()).then_some(Offer::Model(reply)));
  }

  pub(crate) fn offer_adjacent(&mut self, index: usize) {
    let adjacent = self.history.get(index).is_some_and(|text| {
      index != 0 && self.history.get(index + 1) == self.history.first() && valid_line(text)
    });
    self.offer(adjacent.then_some(Offer::Adjacent(index)));
  }

  pub(crate) fn clear_prediction(&mut self) {
    self.offer(None);
  }

  fn offer(&mut self, offer: Option<Offer>) {
    if let Some(predictions) = &mut self.predictions {
      if predictions.offer.is_some() || offer.is_some() {
        predictions.offer = offer;
        self.refresh_prediction();
      }
    }
  }

  pub fn dismiss_prediction(&mut self) -> bool {
    let visible = self.prediction_hint().is_some();
    if let Some(predictions) = self.predictions.as_mut().filter(|_| visible) {
      predictions.offer = None;
      predictions.completion = None;
    }
    visible
  }

  pub(crate) fn prediction_hint(&self) -> Option<Cow<'_, str>> {
    let predictions = self.predictions.as_ref()?;
    if self.is_showing_autocomplete()
      || self.has_pending_autocomplete()
      || self.has_selection()
      || self.is_history_navigation_active()
      || !self.is_cursor_at_end()
    {
      return None;
    }
    let tail = match predictions.completion.as_ref()? {
      Completion::FollowUp { offset } => predictions.offered(&self.history)?.1.get(*offset..)?,
      Completion::History { index, offset } => self.history.get(*index)?.get(*offset..)?,
      Completion::Word(span) => {
        let line = match span.origin {
          Origin::History(index) => self.history.get(index)?,
          Origin::Draft(index) => self.lines.get(index)?,
        };
        let word = line.get(span.range.clone())?;
        if span.uppercase {
          return Some(Cow::Owned(word.to_uppercase()));
        }
        word
      }
    };
    Some(Cow::Borrowed(tail))
  }

  pub(super) fn accept_prediction(&mut self) -> bool {
    let Some(suffix) = self.prediction_hint().map(Cow::into_owned) else {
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
    self.offer = None;
    self.completion = None;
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
    self.completion = match self.predict(draft, history) {
      Ok(completion) => completion,
      Err(error) => {
        tracing::warn!(%error, "prediction unavailable");
        None
      }
    };
  }

  fn offered<'a>(&'a self, history: &'a [String]) -> Option<(FollowUp, &'a str)> {
    match self.offer.as_ref()? {
      Offer::Adjacent(index) => Some((FollowUp::Adjacent, history.get(*index)?.as_str())),
      Offer::Model(reply) => Some((FollowUp::Model, reply.as_str())),
    }
  }

  fn predict(&self, draft: &str, history: &[String]) -> Result<Option<Completion>, Error> {
    let follow_up = match self.offered(history) {
      Some((source, message)) if message.starts_with(draft) => {
        if suffix(message, draft.len()).is_some() {
          source
        } else {
          FollowUp::Blocked
        }
      }
      _ => FollowUp::Absent,
    };
    let eligible = prose(draft);
    let phrase = if eligible {
      self.phrase(draft, history)?
    } else {
      None
    };
    let typed = draft.rsplit([' ', '\n']).next().unwrap_or_default();
    let word = if eligible && !typed.is_empty() && typed.chars().all(letter) {
      self.word(draft, typed, history)?
    } else {
      None
    };
    let source = Source::try_from(Evidence {
      follow_up,
      phrase: phrase.is_some(),
      word: match word.as_ref().map(|span| &span.origin) {
        Some(Origin::History(_)) => Word::History,
        Some(Origin::Draft(_)) => Word::Draft,
        None => Word::Absent,
      },
    })?;
    match source {
      Source::None => Ok(None),
      Source::Model | Source::Adjacent => Ok(Some(Completion::FollowUp {
        offset: draft.len(),
      })),
      Source::Phrase => Ok(phrase),
      Source::HistoryWord | Source::DraftWord => Ok(word.map(Completion::Word)),
    }
  }

  fn phrase(&self, draft: &str, history: &[String]) -> Result<Option<Completion>, Error> {
    if draft.contains('\n') {
      return Ok(None);
    }
    let uppercase = uppercase(draft);
    for &id in &self.prompt_lines {
      let index = self.prompt - id;
      let prompt = &history[index];
      let Some(offset) = prefix_end(prompt, draft, uppercase) else {
        continue;
      };
      if suffix(prompt, offset).is_some() {
        return Ok(Some(Completion::History { index, offset }));
      }
    }
    let Some((before, _)) = draft.rsplit_once(' ') else {
      return Ok(None);
    };
    let anchor = before.rsplit(' ').next().unwrap_or_default();
    let Some(hits) = self.words.get(&anchor.to_lowercase()) else {
      return Ok(None);
    };
    let start = before.len() - anchor.len();
    let mut best: Option<(Rank, &str, Completion)> = None;
    let mut ambiguous = false;
    for &hit in hits.iter().rev() {
      let index = self.prompt - hit.prompt;
      let prompt = &history[index];
      if prompt.contains('\n') {
        continue;
      }
      let Some(end) = prefix_end(&prompt[hit.offset..], &draft[start..], false) else {
        continue;
      };
      let offset = hit.offset + end;
      let Some(tail) = suffix(prompt, offset) else {
        continue;
      };
      let rank = Rank {
        context: context(&draft[..start], &prompt[..hit.offset]),
        latest: hit,
        ..Rank::default()
      };
      if let Some((prior, previous, _)) = &best {
        match rank.compare(prior, tail != *previous)? {
          Decision::Abstain => {
            ambiguous = true;
            continue;
          }
          Decision::Prefer(Ordering::Less | Ordering::Equal) => continue,
          Decision::Prefer(Ordering::Greater) => {}
        }
      }
      ambiguous = false;
      best = Some((rank, tail, Completion::History { index, offset }));
    }
    Ok(best.filter(|_| !ambiguous).map(|(_, _, hint)| hint))
  }

  fn word(&self, draft: &str, typed: &str, history: &[String]) -> Result<Option<WordSpan>, Error> {
    let folded = folded_word(typed);
    let prefix = folded.as_ref();
    let before = &draft[..draft.len() - typed.len()];
    let mut scores = HashMap::<Cow<'_, str>, Rank>::new();
    for (word, hits) in self.words.range::<str, _>((Excluded(prefix), Unbounded)) {
      if !word.starts_with(prefix) {
        break;
      }
      let score = scores.entry(Cow::Borrowed(word)).or_default();
      for &hit in hits {
        let source = &history[self.prompt - hit.prompt];
        score.record(before, &source[..hit.offset], hit);
      }
    }
    for (offset, word) in words(before) {
      let key = folded_word(word);
      if key.len() > prefix.len() && key.starts_with(prefix) {
        let score = scores.entry(key).or_default();
        score.in_draft = true;
        let hit = Occurrence {
          prompt: self.prompt + 1,
          offset,
        };
        score.record(before, &before[..offset], hit);
      }
    }
    let mut best: Option<Rank> = None;
    for score in scores.into_values() {
      if let Some(prior) = &best {
        if score.compare(prior, false)? != Decision::Prefer(Ordering::Greater) {
          continue;
        }
      }
      best = Some(score);
    }
    Ok(best.and_then(|score| {
      let hit = score.latest;
      let (origin, source, start) = if score.in_draft {
        let lead = &draft[..hit.offset];
        let line = lead.bytes().filter(|&b| b == b'\n').count();
        let start = lead.rsplit('\n').next()?.len();
        (Origin::Draft(line), draft, start)
      } else {
        let index = self.prompt - hit.prompt;
        (Origin::History(index), history[index].as_str(), hit.offset)
      };
      let (_, original) = words(&source[hit.offset..]).next()?;
      let end = prefix_end(original, typed, false)?;
      suffix(original, end)?;
      Some(WordSpan {
        origin,
        range: start + end..start + original.len(),
        uppercase: uppercase(typed),
      })
    }))
  }
}

impl Rank {
  fn compare(&self, prior: &Self, conflict: bool) -> Result<Decision, Error> {
    Decision::try_from(Comparisons {
      context: self.context.cmp(&prior.context),
      in_draft: self.in_draft.cmp(&prior.in_draft),
      frequency: self.frequency.cmp(&prior.frequency),
      recency: self.latest.cmp(&prior.latest),
      has_context: self.context != 0 || prior.context != 0,
      conflict,
    })
  }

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
    .take_while(|(a, b)| {
      a.chars()
        .flat_map(char::to_lowercase)
        .eq(b.chars().flat_map(char::to_lowercase))
    })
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

fn uppercase(text: &str) -> bool {
  let mut seen = false;
  for character in text.chars().filter(|c| c.is_alphabetic()) {
    seen = true;
    if !character.is_uppercase() {
      return false;
    }
  }
  seen
}

fn folded_word(word: &str) -> Cow<'_, str> {
  if word.is_ascii() && !word.bytes().any(|b| b.is_ascii_uppercase()) {
    Cow::Borrowed(word)
  } else {
    Cow::Owned(word.to_lowercase())
  }
}

fn letter(c: char) -> bool {
  c.is_alphabetic() || c.general_category_group() == GeneralCategoryGroup::Mark
}

fn valid_line(text: &str) -> bool {
  !text.contains('\n') && prose(text)
}

fn prose(text: &str) -> bool {
  let first = text.trim_start_matches(['¿', '¡']).chars().next();
  first.is_some_and(char::is_alphabetic)
    && !text.chars().any(|c| {
      (c.is_control() && c != '\n') || matches!(c, '/' | '\\' | '`' | '@' | '=' | '<' | '>' | '_')
    })
    && words(text).all(|(_, word)| !word.starts_with('!') && word_like(word))
}

fn word_like(word: &str) -> bool {
  let core = word
    .trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’' && c != '+' && c != '-');
  !core.is_empty()
    && core
      .chars()
      .all(|c| letter(c) || c.is_numeric() || matches!(c, '\'' | '’' | '+' | '-'))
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
