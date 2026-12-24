use std::collections::HashMap;

use eukhe_types::effects::EffectClass;

use crate::wire::Writer;
use crate::{Entry as CoreEntry, Error};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
  pub n: u64,
  pub key: String,
  pub run: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recorded {
  New(u64),
  Known(u64),
}

#[must_use]
pub fn is_irreversible(classes: &[EffectClass]) -> bool {
  let mut request = Writer::new();
  request.tag(0).count(classes.len());
  for class in classes {
    request.nat(u64::from(class.code()));
  }
  CoreEntry::Irreversible.evaluate(&mut request, crate::wire::read_bool)
}

/// # Errors
pub fn record(ledger: &[Entry], key: &str) -> Result<Recorded, Error> {
  let mut keys = Keys::default();
  let mut request = Writer::new();
  request.tag(1);
  entries(&mut request, &mut keys, ledger);
  request.nat(keys.id(key));
  CoreEntry::Irreversible.query(&mut request, |reader| {
    Ok(match reader.tag_of(2, "what recording answers")? {
      0 => Recorded::New(reader.nat()?),
      _ => Recorded::Known(reader.nat()?),
    })
  })
}

/// # Errors
pub fn this_run(ledger: &[Entry], run: u64) -> Result<Vec<u64>, Error> {
  let mut keys = Keys::default();
  let mut request = Writer::new();
  request.tag(2);
  entries(&mut request, &mut keys, ledger);
  request.nat(run);
  CoreEntry::Irreversible.query(&mut request, |reader| reader.list(crate::wire::read_nat))
}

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

fn entries<'a>(request: &mut Writer, keys: &mut Keys<'a>, ledger: &'a [Entry]) {
  request.count(2 * ledger.len());
  for entry in ledger {
    request.nat(keys.id(&entry.key)).nat(entry.run);
  }
}

#[cfg(test)]
mod tests {
  use eukhe_types::effects::EffectClass;

  use super::{is_irreversible, record, this_run, Entry, Recorded};

  fn entry(n: u64, key: &str, run: u64) -> Entry {
    Entry {
      n,
      key: key.to_owned(),
      run,
    }
  }

  #[test]
  fn an_effect_is_irreversible_past_read_write_and_exec() {
    assert_eq!(
      (
        is_irreversible(&[]),
        is_irreversible(&[EffectClass::Read, EffectClass::Write, EffectClass::Exec]),
        is_irreversible(&[EffectClass::Exec, EffectClass::Net]),
        is_irreversible(&[EffectClass::Unknown]),
      ),
      (false, false, true, true)
    );
  }

  #[test]
  fn recording_answers_the_known_id_or_the_next_one() {
    let ledger = [entry(1, "s:a:0", 1), entry(2, "s:b:0", 2)];
    assert_eq!(
      (
        record(&[], "s:a:0").unwrap(),
        record(&ledger, "s:b:0").unwrap(),
        record(&ledger, "s:c:1").unwrap(),
      ),
      (Recorded::New(1), Recorded::Known(2), Recorded::New(3))
    );
  }

  #[test]
  fn the_end_list_is_the_runs_entries_in_order() {
    let ledger = [
      entry(1, "s:a:0", 1),
      entry(2, "s:b:0", 2),
      entry(3, "s:c:0", 1),
    ];
    assert_eq!(
      (
        this_run(&ledger, 1).unwrap(),
        this_run(&ledger, 2).unwrap(),
        this_run(&ledger, 3).unwrap(),
      ),
      (vec![1, 3], vec![2], vec![])
    );
  }
}
