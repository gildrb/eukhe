use eukhe_bend::wire::{Reader, WireError, Writer};
use eukhe_bend::{Entry, Error, Stepper};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tail {
  Whole,
  Torn(usize),
  Odd,
}

/// # Errors
pub(super) fn tail(len: usize, last: Option<usize>) -> Result<Tail, Error> {
  let mut request = Writer::new();
  request.count(len);
  request.optional(last, Writer::count);
  Entry::Log.query(&mut request, |reader| {
    let tag = reader.tag_of(3, "an open of a file")?;
    let tail = if tag == 0 {
      Tail::Whole
    } else if tag == 1 {
      Tail::Torn(reader.count()?)
    } else {
      Tail::Odd
    };
    Ok(tail)
  })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Act {
  FlushParent,
  AppendSide(usize),
  FlushSide(usize),
  FlushDir,
  AppendMain,
  FlushMain,
  Ack,
}

fn read_acts(reader: &mut Reader<'_>) -> Result<Vec<Act>, WireError> {
  let count = reader.count()?;
  let mut acts = Vec::new();
  for _ in 0..count {
    let tag = reader.tag_of(7, "a step of the plan")?;
    acts.push(if tag == 0 {
      Act::FlushParent
    } else if tag == 1 {
      Act::AppendSide(reader.count()?)
    } else if tag == 2 {
      Act::FlushSide(reader.count()?)
    } else if tag == 3 {
      Act::FlushDir
    } else if tag == 4 {
      Act::AppendMain
    } else if tag == 5 {
      Act::FlushMain
    } else {
      Act::Ack
    });
  }
  Ok(acts)
}

#[derive(Debug)]
pub(super) struct Plan {
  core: Stepper,
}

impl Plan {
  /// # Errors
  pub(super) fn open(fsync: bool) -> Result<(Plan, Vec<Act>), Error> {
    let (core, opening) = Stepper::open_with(
      Entry::Log,
      |writer| {
        writer.bool(fsync);
      },
      read_acts,
    )?;
    Ok((Plan { core }, opening))
  }

  /// # Errors
  pub(super) fn commit(&mut self, durable: &[bool]) -> Result<Vec<Act>, Error> {
    self.core.try_decide(
      |writer| {
        writer.list(durable, |w, entry| {
          w.bool(*entry);
        });
      },
      read_acts,
    )
  }
}

#[cfg(test)]
mod tests {
  use super::{tail, Act, Plan, Tail};
  use eukhe_bend::wire::NAT_MAX;

  #[test]
  fn an_open_asks_the_compiled_core() {
    assert_eq!(tail(10, Some(4)).unwrap(), Tail::Torn(5));
  }

  #[test]
  fn an_open_of_any_size_the_wire_carries() {
    let max = usize::try_from(NAT_MAX).unwrap();
    assert_eq!(tail(131_072, Some(131_071)).unwrap(), Tail::Whole);
    assert_eq!(tail(max, Some(max - 1)).unwrap(), Tail::Whole);
    assert_eq!(tail(max, Some(max - 2)).unwrap(), Tail::Torn(max - 1));
    assert_eq!(tail(max, Some(max)).unwrap(), Tail::Odd);
    assert_eq!(tail(max, None).unwrap(), Tail::Torn(0));
  }

  #[test]
  fn a_plan_asks_the_compiled_core() {
    let (mut plan, opening) = Plan::open(true).unwrap();
    assert_eq!(opening, vec![Act::FlushParent]);
    assert_eq!(
      plan.commit(&[true, false]).unwrap(),
      vec![
        Act::AppendSide(0),
        Act::AppendSide(1),
        Act::FlushSide(0),
        Act::FlushSide(1),
        Act::FlushDir,
        Act::AppendMain,
        Act::FlushMain,
        Act::FlushDir,
        Act::Ack,
      ]
    );
  }
}
