use crate::wire::{Writer, NAT_MAX};
use crate::{Entry, Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
  Free,
  Until { until_ms: u64 },
  Dead,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
  Use(u64),
  Hold { at: u64, until_ms: u64 },
  Quota { at: u64, until_ms: u64 },
  Login,
}

/// # Errors
pub fn choose(now_ms: u64, cap_ms: u64, waits: u64, marks: &[Mark]) -> Result<Choice, Error> {
  let mut nats: Vec<u64> = vec![now_ms, cap_ms, waits];
  for mark in marks {
    match mark {
      Mark::Free => nats.push(0),
      Mark::Until { until_ms } => nats.extend([1, *until_ms]),
      Mark::Dead => nats.push(2),
    }
  }
  let mut request = Writer::new();
  request.list(&nats, |w, nat| {
    w.nat((*nat).min(NAT_MAX));
  });
  Entry::Account.query(&mut request, |reader| {
    Ok(match reader.tag_of(4, "an account choice")? {
      0 => Choice::Use(reader.nat()?),
      1 => Choice::Hold {
        at: reader.nat()?,
        until_ms: reader.nat()?,
      },
      2 => Choice::Quota {
        at: reader.nat()?,
        until_ms: reader.nat()?,
      },
      _ => Choice::Login,
    })
  })
}

#[cfg(test)]
mod tests {
  use super::{choose, Choice, Mark};

  #[test]
  fn the_core_chooses_the_first_usable_account() {
    let until = |until_ms| Mark::Until { until_ms };
    assert_eq!(
      [
        choose(10, 25, 1, &[Mark::Dead, until(50), Mark::Free]).unwrap(),
        choose(10, 25, 1, &[until(40), until(30)]).unwrap(),
        choose(10, 25, 0, &[until(40), until(30)]).unwrap(),
        choose(10, 25, 1, &[Mark::Dead]).unwrap(),
      ],
      [
        Choice::Use(2),
        Choice::Hold {
          at: 1,
          until_ms: 30
        },
        Choice::Quota {
          at: 1,
          until_ms: 30
        },
        Choice::Login,
      ]
    );
  }
}
