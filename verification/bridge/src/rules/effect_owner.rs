use std::collections::HashMap;

use crate::wire::Writer;
use crate::{Entry as CoreEntry, Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
  Local,
  Relay,
  Refuse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
  New(u64),
  Known(u64),
  Refused(u64),
}

#[derive(Clone, Copy, Debug)]
pub struct LedgerEntry<'a> {
  pub id: u64,
  pub origin: &'a str,
  pub agent: Option<&'a str>,
  pub key: &'a str,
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

/// # Errors
pub fn route(child: bool, parent: bool) -> Result<Route, Error> {
  let mut request = Writer::new();
  request.nat(0).nat(u64::from(child)).nat(u64::from(parent));
  CoreEntry::EffectOwner.query(&mut request, |reader| {
    Ok(match reader.nat()? {
      0 => Route::Local,
      1 => Route::Relay,
      _ => Route::Refuse,
    })
  })
}

/// # Errors
pub fn admit(
  ledger_root: &str,
  target_root: &str,
  run: u64,
  origin: &str,
  agent: Option<&str>,
  key: &str,
  existing: &[LedgerEntry<'_>],
) -> Result<Outcome, Error> {
  let mut keys = Keys::default();
  let found = existing.iter().find(|entry| entry.key == key);
  let same_identity = found.is_some_and(|entry| entry.origin == origin && entry.agent == agent);
  let values = [
    u64::from(ledger_root == target_root),
    u64::from(run > 0),
    u64::from(origin == target_root),
    u64::from(agent.is_some()),
    keys.id(agent.unwrap_or("")),
    keys.id(target_root),
    keys.id(origin),
    keys.id(key),
    run,
    u64::from(found.is_some()),
    u64::from(same_identity),
    found.map_or(0, |entry| entry.id),
    u64::try_from(existing.len()).unwrap_or(u64::MAX),
  ];
  let mut request = Writer::new();
  request.tag(1).list(&values, |writer, value| {
    writer.nat(*value);
  });
  CoreEntry::EffectOwner.query(&mut request, |reader| {
    let kind = reader.nat()?;
    let value = reader.nat()?;
    Ok(match kind {
      0 => Outcome::New(value),
      1 => Outcome::Known(value),
      _ => Outcome::Refused(value),
    })
  })
}
