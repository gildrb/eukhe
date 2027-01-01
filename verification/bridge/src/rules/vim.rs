use std::sync::{LazyLock, OnceLock};

use crate::wire::{read_nat, read_reply, WireError};
use crate::{call, Entry, Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
  NormalNone,
  NormalDelete,
  NormalYank,
  InsertNone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
  Escape,
  InsertCommand,
  StartDelete,
  StartYank,
  Motion,
  Other,
}

impl State {
  const ALL: [State; 4] = [
    State::NormalNone,
    State::NormalDelete,
    State::NormalYank,
    State::InsertNone,
  ];

  fn code(self) -> u64 {
    match self {
      State::NormalNone => 0,
      State::NormalDelete => 1,
      State::NormalYank => 2,
      State::InsertNone => 3,
    }
  }

  fn from_code(code: u64) -> Result<State, Error> {
    usize::try_from(code)
      .ok()
      .and_then(|index| State::ALL.get(index).copied())
      .ok_or_else(|| {
        WireError::Malformed {
          at: 0,
          expected: "a Vim state",
        }
        .into()
      })
  }
}

impl Command {
  const ALL: [Command; 6] = [
    Command::Escape,
    Command::InsertCommand,
    Command::StartDelete,
    Command::StartYank,
    Command::Motion,
    Command::Other,
  ];

  fn code(self) -> u64 {
    match self {
      Command::Escape => 0,
      Command::InsertCommand => 1,
      Command::StartDelete => 2,
      Command::StartYank => 3,
      Command::Motion => 4,
      Command::Other => 5,
    }
  }
}

static CACHE: LazyLock<[[OnceLock<State>; 6]; 4]> =
  LazyLock::new(|| std::array::from_fn(|_| std::array::from_fn(|_| OnceLock::new())));

/// # Errors
/// Returns the core error when the Vim transition cannot be read.
pub fn step(state: State, command: Command) -> Result<State, Error> {
  let state_index = usize::try_from(state.code()).unwrap_or(0);
  let command_index = usize::try_from(command.code()).unwrap_or(0);
  let slot = &CACHE[state_index][command_index];
  if let Some(next) = slot.get() {
    return Ok(*next);
  }
  let request = format!("{},{},", state.code(), command.code());
  let reply = call(Entry::Vim, &request)?;
  let code = read_reply(&reply, read_nat)?;
  let next = State::from_code(code)?;
  Ok(*slot.get_or_init(|| next))
}
