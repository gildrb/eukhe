use eukhe_types::shell::ShellEffects;

use super::shell::read_effects;
use crate::wire::{read_bool, Reader, WireError, Writer};
use crate::Entry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Covered {
  Ungated,
  EachStep,
  EachCall,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tool {
  pub name: String,
  pub caps: ShellEffects,
  pub gate: Covered,
}

#[must_use]
pub fn registry() -> Vec<Tool> {
  Entry::Runners.evaluate(Writer::new().tag(2), read_roster)
}

#[must_use]
pub fn is_read_tool(name: &str) -> bool {
  Entry::ReadTool.evaluate(Writer::new().prefix(name), read_bool)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatMemory {
  On,
  Off,
}

#[must_use]
pub fn main_roster(chat: ChatMemory) -> Vec<Tool> {
  Entry::Runners.evaluate(
    Writer::new().tag(3).bool(chat == ChatMemory::On),
    read_roster,
  )
}

fn read_roster(reader: &mut Reader<'_>) -> Result<Vec<Tool>, WireError> {
  reader.list(|reader| {
    let name = reader.str()?.to_owned();
    let caps = read_effects(reader)?;
    let gate = reader.choice(
      "a gate",
      &[Covered::Ungated, Covered::EachStep, Covered::EachCall],
    )?;
    Ok(Tool { name, caps, gate })
  })
}
