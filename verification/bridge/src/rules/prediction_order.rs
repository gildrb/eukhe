use std::cmp::Ordering::{self, Equal, Greater, Less};
use std::sync::{LazyLock, OnceLock};

use crate::wire::read_reply;
use crate::{call, Entry, Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Comparisons {
  pub context: Ordering,
  pub in_draft: Ordering,
  pub frequency: Ordering,
  pub recency: Ordering,
  pub has_context: bool,
  pub conflict: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
  Prefer(Ordering),
  Abstain,
}

const CODES: [char; 3] = ['L', 'E', 'G'];
const FLAGS: [char; 2] = ['F', 'T'];
type ByOrder<T> = [T; CODES.len()];
type ByFlag<T> = [T; FLAGS.len()];
type Outcomes = ByFlag<ByFlag<OnceLock<Decision>>>;
type Cache = ByOrder<ByOrder<ByOrder<ByOrder<Outcomes>>>>;
static CACHE: LazyLock<Cache> = LazyLock::new(Cache::default);

fn index(order: Ordering) -> usize {
  match order {
    Less => 0,
    Equal => 1,
    Greater => 2,
  }
}

impl TryFrom<Comparisons> for Decision {
  type Error = Error;

  fn try_from(input: Comparisons) -> Result<Self, Error> {
    let orders = [
      input.context,
      input.in_draft,
      input.frequency,
      input.recency,
    ]
    .map(index);
    let flags = [input.has_context, input.conflict].map(usize::from);
    let [context, draft, frequency, recency] = orders;
    let [has_context, conflict] = flags;
    let slot = &CACHE[context][draft][frequency][recency][has_context][conflict];
    if let Some(decision) = slot.get() {
      return Ok(*decision);
    }
    let request: String = orders
      .map(|i| CODES[i])
      .into_iter()
      .chain(flags.map(|i| FLAGS[i]))
      .collect();
    let reply = call(Entry::PredictionOrder, &request)?;
    let decision = read_reply(&reply, |reader| {
      reader.choice(
        "a prediction order",
        &[
          Self::Prefer(Less),
          Self::Prefer(Equal),
          Self::Prefer(Greater),
          Self::Abstain,
        ],
      )
    })?;
    Ok(*slot.get_or_init(|| decision))
  }
}

#[cfg(test)]
#[path = "prediction_order_tests.rs"]
mod tests;
