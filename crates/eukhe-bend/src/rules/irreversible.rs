use std::collections::HashMap;

use eukhe_types::effects::EffectClass;

use crate::wire::Writer;
use crate::{Entry as CoreEntry, Error};

/// One entry of the ledger, in ledger order. A ledger built by [`record`]
/// holds each entry at its id: the first is 1, the next 2, and so on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
  /// The id (`e<n>`).
  pub n: u64,
  /// The effect's key: recording it again changes nothing.
  pub key: String,
  /// The run it ran in.
  pub run: u64,
}

/// What recording a key answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recorded {
  /// The key is new: append it last with this id.
  New(u64),
  /// The ledger holds the key already, at this id: nothing changes.
  Known(u64),
}

/// Whether an effect of `classes` is irreversible: some class is none of
/// read, write and exec (`Ir.irreversible`).
#[must_use]
pub fn is_irreversible(classes: &[EffectClass]) -> bool {
  let mut request = Writer::new();
  request.tag(0).count(classes.len());
  for class in classes {
    request.nat(u64::from(class.code()));
  }
  CoreEntry::Irreversible.evaluate(&mut request, crate::wire::read_bool)
}

/// What recording `key` on `ledger` answers (`Ir.record`): the id of the
/// entry that holds it, or the id a new last entry gets.
///
/// # Errors
///
/// A number past the wire (a run or a ledger past `wire::NAT_MAX`) or a
/// failure of the compiled core.
pub fn record(ledger: &[Entry], key: &str) -> Result<Recorded, Error> {
  let mut keys = Keys::default();
  let mut request = Writer::new();
  request.tag(1);
  entries(&mut request, &mut keys, ledger);
  request.nat(keys.id(key));
  CoreEntry::Irreversible.query(&mut request, |reader| {
    Ok(match reader.tag_of(2, "what recording answers")? {
      0 => Recorded::New(reader.nat()?),
      // `tag_of` answers a tag below 2: this is 1.
      _ => Recorded::Known(reader.nat()?),
    })
  })
}

/// The ids of the entries of `ledger` that ran in `run`, in ledger order:
/// the end-of-run list (`Ir.report`).
///
/// # Errors
///
/// A number past the wire (a run or a ledger past `wire::NAT_MAX`) or a
/// failure of the compiled core.
pub fn this_run(ledger: &[Entry], run: u64) -> Result<Vec<u64>, Error> {
  let mut keys = Keys::default();
  let mut request = Writer::new();
  request.tag(2);
  entries(&mut request, &mut keys, ledger);
  request.nat(run);
  CoreEntry::Irreversible.query(&mut request, |reader| reader.list(crate::wire::read_nat))
}

/// Interns keys: each distinct key is one number.
#[derive(Default)]
struct Keys<'a> {
  ids: HashMap<&'a str, u64>,
}

impl<'a> Keys<'a> {
  fn id(&mut self, key: &'a str) -> u64 {
    let next = u64::try_from(self.ids.len()).unwrap_or(u64::MAX);
    *self.ids.entry(key).or_insert(next)
  }
}

/// The ledger as the list of each entry's key and run.
fn entries<'a>(request: &mut Writer, keys: &mut Keys<'a>, ledger: &'a [Entry]) {
  request.count(2 * ledger.len());
  for entry in ledger {
    request.nat(keys.id(&entry.key)).nat(entry.run);
  }
}

#[cfg(test)]
#[path = "irreversible_tests.rs"]
mod tests;
