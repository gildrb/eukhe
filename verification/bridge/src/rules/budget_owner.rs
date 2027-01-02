use crate::wire::Writer;
use crate::{Entry, Error};

/// # Errors
pub fn lost_amount(keyed: bool, amount: u64) -> Result<u64, Error> {
  let mut request = Writer::new();
  request.nat(0).nat(u64::from(keyed)).nat(amount);
  Entry::BudgetOwner.query(&mut request, |reader| Ok(reader.nat()?))
}
