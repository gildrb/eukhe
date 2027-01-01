use std::sync::LazyLock;

use eukhe_bend::wire::{Reader, WireError};
use eukhe_bend::{decide, expect_core, Entry};
use eukhe_types::slash_commands::{SlashCommandExecution, SlashCommandRegistry};
use eukhe_types::undo::DiffScope;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PhoneCommand {
  Help,
  Sessions,
  Use(String),
  Latest,
  New,
  Stop,
  Status,
  Memory,
  Model(Option<String>),
  Reasoning(Option<String>),
  ModelAll(Option<String>),
  Restart,
  Effects,
  Undo,
  Diff(DiffScope),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Parsed {
  Command(PhoneCommand),
  Answer(String),
  Prompt,
}

pub(crate) fn parse(text: &str) -> Parsed {
  static SESSION_NAMES: LazyLock<Vec<&str>> = LazyLock::new(|| {
    SlashCommandRegistry::builtin_cached()
      .all()
      .iter()
      .filter(|command| command.execution == SlashCommandExecution::Session)
      .flat_map(|command| std::iter::once(command.name).chain(command.aliases.iter().copied()))
      .collect()
  });
  type PhoneParse = fn(&mut Reader<'_>) -> Result<PhoneCommand, WireError>;
  const PHONE_COMMANDS: [PhoneParse; 15] = [
    |_| Ok(PhoneCommand::Help),
    |_| Ok(PhoneCommand::Sessions),
    |reader| Ok(PhoneCommand::Use(reader.str()?.to_owned())),
    |_| Ok(PhoneCommand::Latest),
    |_| Ok(PhoneCommand::New),
    |_| Ok(PhoneCommand::Stop),
    |_| Ok(PhoneCommand::Status),
    |_| Ok(PhoneCommand::Memory),
    |reader| Ok(PhoneCommand::Model(maybe_str(reader)?)),
    |reader| Ok(PhoneCommand::Reasoning(maybe_str(reader)?)),
    |reader| Ok(PhoneCommand::ModelAll(maybe_str(reader)?)),
    |_| Ok(PhoneCommand::Restart),
    |_| Ok(PhoneCommand::Effects),
    |_| Ok(PhoneCommand::Undo),
    |reader| {
      let scope = reader.tag_of(2, "a diff scope")?;
      Ok(PhoneCommand::Diff(if scope == 0 {
        DiffScope::Turn
      } else {
        DiffScope::All
      }))
    },
  ];
  decide(
    Entry::GatewayCommands,
    |request| {
      request.str(text).count(SESSION_NAMES.len());
      for name in SESSION_NAMES.iter() {
        request.str(name);
      }
    },
    |reader| {
      Ok(match reader.tag_of(3, "a message meaning")? {
        0 => {
          let tag = reader.tag_of(15, "a phone command")?;
          let parse = PHONE_COMMANDS
            .get(tag as usize)
            .copied()
            .unwrap_or(PHONE_COMMANDS[14]);
          Parsed::Command(parse(reader)?)
        }
        1 => {
          let mut answer = reader.str()?.to_owned();
          if text.trim() == "/" {
            answer.push('\n');
            answer.push_str(eukhe_types::slash_commands::RULES_HELP);
          }
          Parsed::Answer(answer)
        }
        2.. => Parsed::Prompt,
      })
    },
  )
}

pub(crate) fn help() -> String {
  let answer = match parse("/") {
    Parsed::Answer(text) => Ok(text),
    Parsed::Command(_) | Parsed::Prompt => Err(WireError::Malformed {
      at: 0,
      expected: "the command list",
    }),
  };
  expect_core(Entry::GatewayCommands, answer)
}

fn maybe_str(reader: &mut Reader<'_>) -> Result<Option<String>, WireError> {
  Ok(if reader.maybe()? {
    Some(reader.str()?.to_owned())
  } else {
    None
  })
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
