use crate::wire::{Reader, WireError};
use crate::{Entry, Error, Stepper};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
  Family,
  Model,
  Host,
}

impl Layer {
  const fn tag(self) -> u64 {
    self as u64
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
  pub layer: Layer,
  pub target: u64,
  pub directive: u64,
  pub value: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
  Fine,
  UnknownDirective,
  ClashesWith(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Query {
  pub family: u64,
  pub model: u64,
  pub host: u64,
}

#[derive(Debug)]
pub struct Book {
  stepper: Stepper,
}

impl Book {
  /// # Errors
  pub fn open(known: &[u64], rules: &[Rule]) -> Result<(Option<Book>, Vec<Verdict>), Error> {
    let (stepper, (compiles, verdicts)) = Stepper::open_with(
      Entry::Quirks,
      |w| {
        w.list(known, |w, directive| {
          w.nat(*directive);
        });
        w.count(rules.len() * 4);
        for rule in rules {
          w.nat(rule.layer.tag())
            .nat(rule.target)
            .nat(rule.directive)
            .nat(rule.value);
        }
      },
      get_open,
    )?;
    Ok((compiles.then_some(Book { stepper }), verdicts))
  }

  /// # Errors
  pub fn lookup(&mut self, query: Query, directive: u64) -> Result<Option<u64>, Error> {
    self.stepper.try_decide(
      |w| {
        w.count(4)
          .nat(query.family)
          .nat(query.model)
          .nat(query.host)
          .nat(directive);
      },
      |reply| reply.optional(Reader::nat),
    )
  }
}

fn get_open(reply: &mut Reader<'_>) -> Result<(bool, Vec<Verdict>), WireError> {
  let compiles = reply.bool()?;
  let verdicts = reply.list(|reply| {
    Ok(match reply.tag_of(3, "a verdict")? {
      0 => Verdict::Fine,
      1 => Verdict::UnknownDirective,
      _ => Verdict::ClashesWith(reply.count()?),
    })
  })?;
  Ok((compiles, verdicts))
}

#[cfg(test)]
#[path = "quirks_tests.rs"]
mod tests;
