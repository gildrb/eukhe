use super::{Choice, Error, Matches};

#[test]
fn exact_ambiguity_blocks_even_a_unique_alternate() -> Result<(), Error> {
  for (exact, alternate, expected) in [
    (0, 0, Choice::Abstain),
    (0, 1, Choice::Alternate),
    (0, 2, Choice::Abstain),
    (1, 1, Choice::Exact),
    (1, usize::MAX, Choice::Exact),
    (2, 1, Choice::Abstain),
    (usize::MAX, 1, Choice::Abstain),
  ] {
    assert_eq!(Choice::try_from(Matches { exact, alternate })?, expected);
  }
  Ok(())
}
