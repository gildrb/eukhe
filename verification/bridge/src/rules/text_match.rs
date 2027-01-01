use crate::{call, wire, CallError, Entry, Error};

pub struct Matches {
  pub exact: usize,
  pub alternate: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
  Abstain,
  Exact,
  Alternate,
}

fn multiplicity(count: usize) -> u8 {
  match count {
    0 => b'Z',
    1 => b'O',
    _ => b'M',
  }
}

impl TryFrom<Matches> for Choice {
  type Error = Error;

  fn try_from(matches: Matches) -> Result<Self, Error> {
    let input = [multiplicity(matches.exact), multiplicity(matches.alternate)];
    let request = std::str::from_utf8(&input).map_err(|_| CallError::Abi)?;
    let reply = call(Entry::TextMatch, request)?;
    Ok(wire::read_reply(&reply, |reader| {
      reader.choice(
        "a text match",
        &[Self::Abstain, Self::Exact, Self::Alternate],
      )
    })?)
  }
}

#[cfg(test)]
#[path = "text_match_tests.rs"]
mod tests;
