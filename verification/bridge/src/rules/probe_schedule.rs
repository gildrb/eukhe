use super::verify::Label;
use crate::wire::{read_bool, saturate, Writer};
use crate::{Entry, Error};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
  pub ended: Label,
  pub refuted: bool,
  pub automatic: bool,
  pub has_command: bool,
  pub attempted: usize,
}

/// # Errors
/// Returns the core error if the probe decision cannot be read.
pub fn launch(facts: Facts) -> Result<bool, Error> {
  let mut request = Writer::new();
  request
    .tag(facts.ended.tag())
    .bool(facts.refuted)
    .bool(facts.automatic)
    .bool(facts.has_command)
    .nat(saturate(facts.attempted));
  Entry::ProbeSchedule.query(&mut request, read_bool)
}
