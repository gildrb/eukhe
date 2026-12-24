use crate::wire::{Reader, WireError, Writer, NAT_MAX};
use crate::{Entry, Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
  Failed { failures: u64, retries: u64 },
  Login,
  Quota { until_ms: u64 },
  Unset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
  Keep,
  Switch(u64),
  Hold { until_ms: u64 },
  End(Why),
}

/// # Errors
pub fn choose(
  why: Why,
  candidates: &[u64],
  defaults: &[u64],
  tried: &[u64],
) -> Result<Choice, Error> {
  let mut nats = why_nats(why);
  nats.push(u64::try_from(candidates.len()).unwrap_or(u64::MAX));
  nats.extend_from_slice(candidates);
  nats.push(u64::try_from(defaults.len()).unwrap_or(u64::MAX));
  nats.extend_from_slice(defaults);
  nats.extend_from_slice(tried);
  let mut request = Writer::new();
  request.list(&nats, |w, nat| {
    w.nat((*nat).min(NAT_MAX));
  });
  Entry::Fallback.query(&mut request, |reader| {
    Ok(match reader.tag_of(4, "a fallback choice")? {
      0 => Choice::Keep,
      1 => Choice::Switch(offered(reader, candidates, defaults)?),
      2 => Choice::Hold {
        until_ms: reader.nat()?,
      },
      _ => Choice::End(read_why(reader)?),
    })
  })
}

fn why_nats(why: Why) -> Vec<u64> {
  match why {
    Why::Failed { failures, retries } => vec![0, failures, retries],
    Why::Login => vec![1],
    Why::Quota { until_ms } => vec![2, until_ms],
    Why::Unset => vec![3],
  }
}

fn read_why(reader: &mut Reader<'_>) -> Result<Why, WireError> {
  Ok(match reader.tag_of(4, "a fallback failure")? {
    0 => Why::Failed {
      failures: reader.nat()?,
      retries: reader.nat()?,
    },
    1 => Why::Login,
    2 => Why::Quota {
      until_ms: reader.nat()?,
    },
    _ => Why::Unset,
  })
}

fn offered(
  reader: &mut Reader<'_>,
  candidates: &[u64],
  defaults: &[u64],
) -> Result<u64, WireError> {
  let model = reader.nat()?;
  if candidates
    .iter()
    .chain(defaults)
    .any(|offered| offered.min(&NAT_MAX) == &model)
  {
    Ok(model)
  } else {
    Err(WireError::malformed(
      "one of the candidates or the defaults",
    ))
  }
}

#[cfg(test)]
mod tests {
  use super::{choose, Choice, Why};

  #[test]
  fn the_core_chooses_the_first_untried_candidate_then_default() {
    let failed = |failures| Why::Failed {
      failures,
      retries: 2,
    };
    assert_eq!(
      [
        choose(failed(2), &[4, 7], &[], &[0]).unwrap(),
        choose(failed(3), &[4, 7], &[9], &[0, 4]).unwrap(),
        choose(Why::Login, &[], &[], &[0]).unwrap(),
        choose(Why::Login, &[4], &[4, 6], &[0, 4]).unwrap(),
        choose(failed(3), &[], &[], &[0]).unwrap(),
        choose(Why::Quota { until_ms: 99 }, &[5], &[], &[0, 5]).unwrap(),
        choose(Why::Quota { until_ms: 99 }, &[5], &[], &[0]).unwrap(),
        choose(Why::Unset, &[3, 1], &[], &[]).unwrap(),
      ],
      [
        Choice::Keep,
        Choice::Switch(7),
        Choice::End(Why::Login),
        Choice::Switch(6),
        Choice::End(failed(3)),
        Choice::Hold { until_ms: 99 },
        Choice::Switch(5),
        Choice::Switch(3),
      ]
    );
  }
}
