use crate::wire::{Reader, WireError, Writer};
use crate::{Entry, Error};

fn read_amount(reader: &mut Reader<'_>) -> Result<u64, WireError> {
  reader.nat()
}

/// # Errors
pub fn lost_amount(keyed: bool, amount: u64) -> Result<u64, Error> {
  let mut request = Writer::new();
  request.nat(0).nat(u64::from(keyed)).nat(amount);
  Entry::BudgetOwner.query(&mut request, read_amount)
}
