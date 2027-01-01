use crate::wire::Writer;
use crate::{Entry, Error};

pub struct Lifecycle {
  pub same_input: bool,
  pub settled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposition {
  Keep,
  Carry,
  Retire,
}

impl TryFrom<Lifecycle> for Disposition {
  type Error = Error;

  fn try_from(lifecycle: Lifecycle) -> Result<Self, Error> {
    let mut request = Writer::new();
    request.bool(lifecycle.same_input).bool(lifecycle.settled);
    Entry::Review.query(&mut request, |reader| {
      reader.choice(
        "a review disposition",
        &[Self::Keep, Self::Carry, Self::Retire],
      )
    })
  }
}
