use crate::wire::{Reader, WireError, Writer};
use crate::{Entry, Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sub {
  InputQueued,
  InputPlaced { entry: u64 },
  InputAnswered { entry: u64, answer: u64 },
  InputUnanswered { entry: Option<u64> },
  WriteQueued,
  WriteDone { entry: u64 },
  WriteUnanswered,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
  Place { entry: u64 },
  Answer { answer: u64 },
  Unanswered,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
  NotQueued,
  NotPlacedInput,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out {
  Stays,
  Moves(Sub),
  Refused(Why),
}

fn put_sub(request: &mut Writer, sub: Sub) {
  match sub {
    Sub::InputQueued => request.tag(0),
    Sub::InputPlaced { entry } => request.tag(1).nat(entry),
    Sub::InputAnswered { entry, answer } => request.tag(2).nat(entry).nat(answer),
    Sub::InputUnanswered { entry: None } => request.tag(3),
    Sub::InputUnanswered { entry: Some(entry) } => request.tag(4).nat(entry),
    Sub::WriteQueued => request.tag(5),
    Sub::WriteDone { entry } => request.tag(6).nat(entry),
    Sub::WriteUnanswered => request.tag(7),
  };
}

fn get_sub(reply: &mut Reader<'_>) -> Result<Sub, WireError> {
  Ok(match reply.tag_of(8, "a submission")? {
    0 => Sub::InputQueued,
    1 => Sub::InputPlaced {
      entry: reply.nat()?,
    },
    2 => Sub::InputAnswered {
      entry: reply.nat()?,
      answer: reply.nat()?,
    },
    3 => Sub::InputUnanswered { entry: None },
    4 => Sub::InputUnanswered {
      entry: Some(reply.nat()?),
    },
    5 => Sub::WriteQueued,
    6 => Sub::WriteDone {
      entry: reply.nat()?,
    },
    _ => Sub::WriteUnanswered,
  })
}

/// # Errors
pub fn step(sub: Sub, change: Change) -> Result<Out, Error> {
  let mut request = Writer::new();
  put_sub(&mut request, sub);
  match change {
    Change::Place { entry } => request.tag(0).nat(entry),
    Change::Answer { answer } => request.tag(1).nat(answer),
    Change::Unanswered => request.tag(2),
  };
  Entry::Submission.query(&mut request, |reply| {
    Ok(match reply.tag_of(3, "an outcome")? {
      0 => Out::Stays,
      1 => Out::Moves(get_sub(reply)?),
      _ => Out::Refused(reply.choice("a refusal", &[Why::NotQueued, Why::NotPlacedInput])?),
    })
  })
}

#[cfg(test)]
mod tests {
  use super::{step, Change, Out, Sub, Why};

  #[test]
  fn the_codec_carries_each_outcome_through_the_core() {
    assert_eq!(
      step(Sub::InputPlaced { entry: 7 }, Change::Answer { answer: 9 }).unwrap(),
      Out::Moves(Sub::InputAnswered {
        entry: 7,
        answer: 9
      })
    );
    assert_eq!(
      step(Sub::InputQueued, Change::Answer { answer: 9 }).unwrap(),
      Out::Refused(Why::NotPlacedInput)
    );
    assert_eq!(
      step(Sub::WriteUnanswered, Change::Unanswered).unwrap(),
      Out::Stays
    );
  }
}
