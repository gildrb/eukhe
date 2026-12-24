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
mod tests {
  use super::{Book, Layer, Query, Rule, Verdict};

  #[test]
  fn the_core_compiles_and_looks_up() {
    let rule = |layer, target, directive, value| Rule {
      layer,
      target,
      directive,
      value,
    };
    let (book, verdicts) = Book::open(
      &[0, 1],
      &[
        rule(Layer::Family, 1, 0, 5),
        rule(Layer::Model, 2, 0, 7),
        rule(Layer::Host, 3, 1, 9),
      ],
    )
    .unwrap();
    let mut book = book.unwrap();
    let query = Query {
      family: 1,
      model: 2,
      host: 0,
    };
    assert_eq!(
      (
        verdicts,
        book.lookup(query, 0).unwrap(),
        book.lookup(query, 1).unwrap(),
      ),
      (vec![Verdict::Fine; 3], Some(7), None)
    );
    let (book, verdicts) = Book::open(
      &[0],
      &[
        rule(Layer::Model, 2, 0, 7),
        rule(Layer::Model, 2, 0, 8),
        rule(Layer::Host, 3, 4, 1),
      ],
    )
    .unwrap();
    assert!(book.is_none());
    assert_eq!(
      verdicts,
      vec![
        Verdict::ClashesWith(1),
        Verdict::Fine,
        Verdict::UnknownDirective
      ]
    );
  }
}
