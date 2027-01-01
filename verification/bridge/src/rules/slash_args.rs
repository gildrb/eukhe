use crate::wire::{Reader, WireError, Writer};
use crate::Entry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoName {
  Auto,
  Autonomous,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
  Unlimited,
  Value(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateOptions {
  pub commands: Option<Vec<String>>,
  pub max_retries: Option<u64>,
  pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutonomousOptions {
  pub max_continuations: Option<Limit>,
  pub max_turns: Option<Limit>,
  pub max_tokens: Option<Limit>,
  pub timeout_ms: Option<Limit>,
  pub gates: Option<GateOptions>,
  pub subagent_keep_alive_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoArgs {
  Status,
  On(AutonomousOptions),
  Off,
  Task { text: String },
  Error(String),
}

const GOAL: u32 = 0;
const AUTO: u32 = 1;
const WORDS: u32 = 2;
const AUTO_COMMAND: u32 = 3;
const AUTONOMOUS: u32 = 4;

#[must_use]
pub fn auto(name: AutoName, args: &str) -> AutoArgs {
  Entry::SlashArgs.evaluate(Writer::new().tag(name_tag(name)).str(args), answer)
}

#[must_use]
pub fn auto_command(name: AutoName, args: &str) -> AutoArgs {
  Entry::SlashArgs.evaluate(
    Writer::new()
      .tag(AUTO_COMMAND)
      .bool(name == AutoName::Autonomous)
      .str(args),
    answer,
  )
}

#[must_use]
pub fn goal_pointer(args: &str) -> String {
  Entry::SlashArgs.evaluate(Writer::new().tag(GOAL).str(args), crate::wire::read_string)
}

#[must_use]
pub fn words(args: &str) -> Vec<String> {
  Entry::SlashArgs.evaluate(Writer::new().tag(WORDS).str(args), strings)
}

fn name_tag(name: AutoName) -> u32 {
  match name {
    AutoName::Auto => AUTO,
    AutoName::Autonomous => AUTONOMOUS,
  }
}

fn answer(reader: &mut Reader<'_>) -> Result<AutoArgs, WireError> {
  Ok(match reader.tag_of(5, "an /auto answer")? {
    0 => AutoArgs::Status,
    1 => AutoArgs::On(options(reader)?),
    2 => AutoArgs::Off,
    3 => AutoArgs::Error(reader.str()?.to_string()),
    _ => AutoArgs::Task {
      text: reader.str()?.to_string(),
    },
  })
}

fn options(reader: &mut Reader<'_>) -> Result<AutonomousOptions, WireError> {
  let max_continuations = limit(reader)?;
  let max_turns = limit(reader)?;
  let max_tokens = limit(reader)?;
  let timeout_ms = limit(reader)?;
  let gates = reader.optional(|reader| {
    Ok(GateOptions {
      commands: reader.optional(strings)?,
      max_retries: maybe_digits(reader)?,
      timeout_ms: maybe_digits(reader)?,
    })
  })?;
  Ok(AutonomousOptions {
    max_continuations,
    max_turns,
    max_tokens,
    timeout_ms,
    gates,
    subagent_keep_alive_ms: maybe_digits(reader)?,
  })
}

fn limit(reader: &mut Reader<'_>) -> Result<Option<Limit>, WireError> {
  reader.optional(|reader| {
    Ok(match reader.tag_of(2, "a limit")? {
      0 => Limit::Unlimited,
      _ => Limit::Value(digits(reader.str()?)?),
    })
  })
}

fn maybe_digits(reader: &mut Reader<'_>) -> Result<Option<u64>, WireError> {
  reader.optional(|reader| digits(reader.str()?))
}

fn strings(reader: &mut Reader<'_>) -> Result<Vec<String>, WireError> {
  reader.list(crate::wire::read_string)
}

fn digits(text: &str) -> Result<u64, WireError> {
  text
    .parse()
    .map_err(|_| WireError::malformed("the digits of a u64"))
}

#[cfg(test)]
#[path = "slash_args_tests.rs"]
mod tests;
