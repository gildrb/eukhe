use std::ops::Bound::{self, Excluded, Included, Unbounded};
use std::ops::RangeBounds;

pub(super) type Revision = [u8; 3];

type Interval = (Bound<Revision>, Bound<Revision>);
type Comparison = fn(Revision) -> Interval;

const COMPARISONS: [(&str, Comparison); 5] = [
  (">=", |min| (Included(min), Unbounded)),
  (">", |min| (Excluded(min), Unbounded)),
  ("<=", |max| (Unbounded, Included(max))),
  ("<", |max| (Unbounded, Excluded(max))),
  ("=", |exact| (Included(exact), Included(exact))),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Range {
  terms: Vec<Interval>,
}

fn component(digits: &[u8]) -> Option<u8> {
  if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
    return None;
  }
  digits.iter().try_fold(0u8, |value, digit| {
    value.checked_mul(10)?.checked_add(digit - b'0')
  })
}

fn leading(mut value: &[u8]) -> Option<Revision> {
  let mut out = [0; 3];
  for (count, slot) in out.iter_mut().enumerate() {
    let len = value
      .iter()
      .take_while(|byte| byte.is_ascii_digit())
      .count();
    let (digits, suffix) = value.split_at(len);
    let size = suffix.first().is_some_and(u8::is_ascii_alphabetic);
    let Some(part) = component(digits).filter(|_| !size) else {
      return (count > 0).then_some(out);
    };
    *slot = part;
    let [b'.' | b'-', tail @ ..] = suffix else {
      break;
    };
    value = tail;
  }
  Some(out)
}

pub(super) fn of(id: &str, prefix: &str) -> Option<Revision> {
  let lower = id.trim().to_lowercase();
  let bare = lower.rsplit('/').next().unwrap_or_default();
  let tail = bare.strip_prefix(prefix)?;
  let digit = tail.find(|c: char| c.is_ascii_digit())?;
  leading(&tail.as_bytes()[digit..])
}

fn operand(text: &str) -> Option<Revision> {
  let mut revision = [0; 3];
  for (index, part) in text.split('.').enumerate() {
    *revision.get_mut(index)? = component(part.as_bytes())?;
  }
  Some(revision)
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RevisionRangeError {
  #[error("`{term}` has no comparison")]
  NoComparison { term: String },
  #[error("`{term}` has no revision of 1 to 3 components")]
  BadOperand { term: String },
  #[error("the range has no comparison")]
  Empty,
}

impl Range {
  pub(super) fn parse(text: &str) -> Result<Self, RevisionRangeError> {
    let terms = text
      .split_whitespace()
      .map(|term| {
        let Some((interval, text)) = COMPARISONS
          .into_iter()
          .find_map(|(sign, interval)| term.strip_prefix(sign).map(|operand| (interval, operand)))
        else {
          return Err(::core::convert::Into::into(
            RevisionRangeError::NoComparison {
              term: term.to_owned(),
            },
          ));
        };
        let Some(revision) = operand(text) else {
          return Err(::core::convert::Into::into(
            RevisionRangeError::BadOperand {
              term: term.to_owned(),
            },
          ));
        };
        Ok(interval(revision))
      })
      .collect::<Result<Vec<_>, RevisionRangeError>>()?;
    if terms.is_empty() {
      return Err(RevisionRangeError::Empty);
    }
    Ok(Self { terms })
  }

  pub(super) fn holds(&self, revision: Revision) -> bool {
    self.terms.iter().all(|term| term.contains(&revision))
  }
}

#[cfg(test)]
#[path = "revision_tests.rs"]
mod tests;
