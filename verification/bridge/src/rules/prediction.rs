use std::sync::{LazyLock, OnceLock};

use crate::wire::read_reply;
use crate::{call, Entry, Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
  None,
  Adjacent,
  Model,
  Phrase,
  HistoryWord,
  DraftWord,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FollowUp {
  Absent,
  Blocked,
  Adjacent,
  Model,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Word {
  Absent,
  History,
  Draft,
}

pub struct Evidence {
  pub follow_up: FollowUp,
  pub phrase: bool,
  pub word: Word,
}

const FOLLOW_UPS: [char; 4] = ['N', 'B', 'A', 'M'];
const FLAGS: [char; 2] = ['F', 'T'];
const WORDS: [char; 3] = ['N', 'H', 'D'];
type ByWord = [OnceLock<Source>; WORDS.len()];
type Cache = [[ByWord; FLAGS.len()]; FOLLOW_UPS.len()];
static CACHE: LazyLock<Cache> = LazyLock::new(Cache::default);

impl TryFrom<Evidence> for Source {
  type Error = Error;

  fn try_from(evidence: Evidence) -> Result<Self, Error> {
    let follow_up = evidence.follow_up as usize;
    let phrase = usize::from(evidence.phrase);
    let word = evidence.word as usize;
    let slot = &CACHE[follow_up][phrase][word];
    if let Some(source) = slot.get() {
      return Ok(*source);
    }
    let request: String = [FOLLOW_UPS[follow_up], FLAGS[phrase], WORDS[word]]
      .into_iter()
      .collect();
    let reply = call(Entry::Prediction, &request)?;
    let source = read_reply(&reply, |reader| {
      reader.choice(
        "a prediction source",
        &[
          Self::None,
          Self::Adjacent,
          Self::Model,
          Self::Phrase,
          Self::HistoryWord,
          Self::DraftWord,
        ],
      )
    })?;
    Ok(*slot.get_or_init(|| source))
  }
}

#[cfg(test)]
#[path = "prediction_tests.rs"]
mod tests;
