use crate::wire::Writer;
use crate::{Entry, Error};

#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Copy)]
pub struct Facts {
  pub durable: bool,
  pub primary_lasting: bool,
  pub candidate_lasting: bool,
  pub unsent: bool,
  pub emitted: bool,
  pub status: Option<u16>,
}

/// # Errors
/// Returns a core or wire error if admission could not be decided.
pub fn admit(facts: Facts) -> Result<bool, Error> {
  let mut request = Writer::new();
  request
    .bool(facts.durable)
    .bool(facts.primary_lasting)
    .bool(facts.candidate_lasting)
    .bool(facts.unsent)
    .bool(facts.emitted);
  super::stream_failure::put_status(&mut request, facts.status);
  Entry::Transmission.query(&mut request, crate::wire::read_bool)
}
