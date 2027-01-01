use crate::wire::Writer;
use crate::{Entry, Error};

pub struct Approval {
  pub authorized: bool,
  pub bound: bool,
  pub unused: bool,
}

pub struct Review {
  pub settled: bool,
  pub certified: bool,
  pub current: bool,
}

pub enum Decision {
  Deny,
  Spend,
}

impl TryFrom<(Approval, Review)> for Decision {
  type Error = Error;

  fn try_from((approval, review): (Approval, Review)) -> Result<Self, Error> {
    let mut request = Writer::new();
    request
      .bool(approval.authorized)
      .bool(approval.bound)
      .bool(review.settled)
      .bool(review.certified)
      .bool(review.current)
      .bool(approval.unused);
    if Entry::Delivery.query(&mut request, crate::wire::read_bool)? {
      Ok(Self::Spend)
    } else {
      Ok(Self::Deny)
    }
  }
}
