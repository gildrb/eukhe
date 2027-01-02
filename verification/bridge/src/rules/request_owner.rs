use crate::wire::{Reader, WireError, Writer};
use crate::{Entry, Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
  Resume,
  Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dedup {
  Undeclared,
  Lasting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cut {
  Undeclared,
  Capped,
  Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
  Go,
  Retry { cut: Cut, next: u64 },
  End { cut: Cut },
  Silent,
}

/// # Errors
pub fn decide(
  mode: Mode,
  dedup: Dedup,
  sends: u32,
  resends: u32,
  attempt: u64,
  max_retries: u32,
) -> Result<Action, Error> {
  let mode_tag = match mode {
    Mode::Resume => 0,
    Mode::Stop => 1,
  };
  let dedup_tag = match dedup {
    Dedup::Undeclared => 0,
    Dedup::Lasting => 1,
  };
  let mut request = Writer::new();
  request
    .nat(mode_tag)
    .nat(dedup_tag)
    .nat(u64::from(sends))
    .nat(u64::from(resends))
    .nat(attempt)
    .nat(u64::from(max_retries));
  Entry::RequestOwner.query(&mut request, parse)
}

fn parse_cut(reader: &mut Reader<'_>) -> Result<Cut, WireError> {
  reader.choice(
    "a request cut",
    &[Cut::Undeclared, Cut::Capped, Cut::Stopped],
  )
}

fn parse(reader: &mut Reader<'_>) -> Result<Action, WireError> {
  let tag = reader.tag_of(4, "a request owner action")?;
  match tag {
    0 => {
      let _ = reader.nat()?;
      let _ = reader.nat()?;
      Ok(Action::Go)
    }
    1 => {
      let cut = parse_cut(reader)?;
      let next = reader.nat()?;
      Ok(Action::Retry { cut, next })
    }
    2 => {
      let cut = parse_cut(reader)?;
      let _ = reader.nat()?;
      Ok(Action::End { cut })
    }
    _ => {
      let _ = reader.nat()?;
      let _ = reader.nat()?;
      Ok(Action::Silent)
    }
  }
}
