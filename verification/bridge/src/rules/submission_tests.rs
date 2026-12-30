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
