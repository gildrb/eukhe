use crate::wire::{Reader, WireError, Writer};
use crate::{expect_core, Entry, Error, Stepper};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Class {
  Person,
  Email,
  Phone,
  Ip,
  Id,
  Key,
  Card,
  Iban,
}

impl Class {
  pub const ALL: [Class; 8] = [
    Class::Person,
    Class::Email,
    Class::Phone,
    Class::Ip,
    Class::Id,
    Class::Key,
    Class::Card,
    Class::Iban,
  ];

  #[must_use]
  pub const fn name(self) -> &'static str {
    match self {
      Class::Person => "PERSON",
      Class::Email => "EMAIL",
      Class::Phone => "PHONE",
      Class::Ip => "IP",
      Class::Id => "ID",
      Class::Key => "KEY",
      Class::Card => "CARD",
      Class::Iban => "IBAN",
    }
  }

  const fn tag(self) -> u32 {
    self as u32
  }
}

pub const BEFORE_BYTES: usize = 48;

pub const REST_CHARS: usize = 48;

pub const WORD_MARK: char = '\u{aa}';

pub const OTHER_MARK: char = '\u{a0}';

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
  pub before: String,
  pub rest: String,
}

#[must_use]
pub fn ip_ends(candidates: &[Candidate]) -> Vec<Option<usize>> {
  if candidates.is_empty() {
    return Vec::new();
  }
  let mut request = Writer::new();
  request.count(candidates.len() * 2);
  for candidate in candidates {
    request.str(&candidate.before).str(&candidate.rest);
  }
  Entry::Privacy.evaluate(&mut request, |reader| {
    reader.list(|r| Ok(r.count()?.checked_sub(1)))
  })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
  Mapped(u64),
  OneWay,
}

#[derive(Debug)]
pub struct Tokens {
  stepper: Stepper,
  mapped: Vec<Class>,
}

impl Default for Tokens {
  fn default() -> Self {
    Self::open()
  }
}

impl Tokens {
  #[must_use]
  pub fn open() -> Self {
    let opened = Stepper::open_with(Entry::Privacy, |_| {}, get_classes);
    let (stepper, mapped) = expect_core(Entry::Privacy, opened);
    Tokens { stepper, mapped }
  }

  #[must_use]
  pub fn mapped(&self) -> &[Class] {
    &self.mapped
  }

  /// # Errors
  pub fn scrub(&mut self, values: &[(Class, &str)]) -> Result<Vec<Token>, Error> {
    self.stepper.try_decide(
      |w| {
        w.tag(0).count(values.len());
        for (class, _) in values {
          w.tag(class.tag());
        }
        w.list(values, |w, (_, value)| {
          w.str(value);
        });
      },
      |reader| get_tokens(reader, values.len()),
    )
  }

  #[must_use]
  pub fn restore(&mut self, tokens: &[(Class, u32)]) -> Vec<Option<String>> {
    self.stepper.decide(
      |w| {
        w.tag(1).count(tokens.len());
        for (class, _) in tokens {
          w.tag(class.tag());
        }
        w.list(tokens, |w, (_, index)| {
          w.nat(u64::from(*index));
        });
      },
      |reader| get_values(reader, tokens.len()),
    )
  }
}

fn class_of(tag: u64) -> Option<Class> {
  Class::ALL
    .into_iter()
    .find(|class| u64::from(class.tag()) == tag)
}

fn get_classes(reader: &mut Reader<'_>) -> Result<Vec<Class>, WireError> {
  reader.list(|reader| {
    let tag = reader.nat()?;
    class_of(tag).ok_or(WireError::malformed("a class tag"))
  })
}

fn get_tokens(reader: &mut Reader<'_>, expected: usize) -> Result<Vec<Token>, WireError> {
  reader.one_per(expected, "one token per value", |reader| {
    Ok(match reader.nat()? {
      0 => Token::OneWay,
      index => Token::Mapped(index),
    })
  })
}

fn get_values(reader: &mut Reader<'_>, expected: usize) -> Result<Vec<Option<String>>, WireError> {
  reader.one_per(
    expected,
    "one value per token",
    crate::wire::read_optional_string,
  )
}

#[cfg(test)]
#[path = "privacy_tests.rs"]
mod tests;
