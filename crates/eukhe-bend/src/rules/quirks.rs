use crate::wire::{Reader, WireError};
use crate::{Entry, Error, Stepper};

/// The layer of a rule (`If.Lay`, its wire tag). A higher layer wins.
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

/// One rule (`If.Rule`): at `layer`, for `target`, `directive` has
/// `value`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
  pub layer: Layer,
  pub target: u64,
  pub directive: u64,
  pub value: u64,
}

/// The compiler's verdict on one rule (`If.Verdict`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
  /// The rule compiles.
  Fine,
  /// Its directive is not one of the known directives.
  UnknownDirective,
  /// It clashes with the rule of this index (the first later rule of its
  /// layer, target and directive with another value).
  ClashesWith(usize),
}

/// The targets a query names, one per layer (`If.Query`). A layer that
/// names no target takes an id that no rule targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Query {
  pub family: u64,
  pub model: u64,
  pub host: u64,
}

/// A rulebook that compiles, kept in the core's stepper.
#[derive(Debug)]
pub struct Book {
  stepper: Stepper,
}

impl Book {
  /// Compiles `rules` over the directives `known`: the verdict on each
  /// rule, in order, and the book when every verdict is
  /// [`Verdict::Fine`] (the rulebook compiles).
  ///
  /// # Errors
  ///
  /// [`Error`] only from an inconsistent build (see [`crate::expect_core`]),
  /// or a number past the wire's largest Nat.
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

  /// The value of `directive` for `query`: the rule of the highest layer
  /// whose target the query names; `None` when no rule applies.
  ///
  /// # Errors
  ///
  /// [`Error`] only from an inconsistent build (see [`crate::expect_core`]),
  /// or a number past the wire's largest Nat.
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

/// The open's reply: whether the rulebook compiles, and each rule's verdict.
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
