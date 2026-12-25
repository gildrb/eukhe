use eukhe_bend::wire::{Reader, WireError};
use eukhe_bend::{decide, expect_core, Entry};
use eukhe_types::slash_commands::SESSION_SLASH_COMMAND_NAMES;
use eukhe_types::undo::DiffScope;

/// A phone command (case-insensitive name, exact argument count).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PhoneCommand {
  Help,
  Sessions,
  /// `/use N`, with `N` as written.
  Use(String),
  Latest,
  New,
  Stop,
  Status,
  Memory,
  /// `/model` lists; `/model N` switches to the Nth listed model.
  Model(Option<String>),
  /// `/reasoning` shows; `/reasoning <level>` sets it.
  Reasoning(Option<String>),
  /// `/model all` lists; `/model all N` makes the Nth listed model the
  /// model of every role.
  ModelAll(Option<String>),
  /// `/restart`: start the gateway again on the installed build.
  Restart,
  /// `/effects`: the session's ledger of irreversible effects.
  Effects,
  /// `/undo`: restore the workspace to the start of the last prompt.
  Undo,
  /// `/diff` (since the last prompt started) or `/diff all` (since the
  /// session's first prompt).
  Diff(DiffScope),
}

/// What one text message means to the gateway.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Parsed {
  Command(PhoneCommand),
  /// A command-shaped message that runs nothing: the gateway answers it
  /// (the command list, a usage line, or a suggestion) and the agent
  /// never sees it.
  Answer(String),
  /// Text for the agent.
  Prompt,
}

/// Parse one text message (without images).
///
/// A first word of `/` plus letters, digits, `-` or `_` is command-shaped;
/// any other text (a path such as `/tmp/x`, a sentence) goes to the agent,
/// and so does a session command (`/compact`, ...): the session runs it.
/// A command-shaped message that names a command with the wrong arguments
/// gets its usage; an unknown name alone gets suggestions; an unknown name
/// followed by more words goes to the agent. A Signal message body is far
/// below the wire's `STR_MAX`.
pub(crate) fn parse(text: &str) -> Parsed {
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
      request.str(text).count(SESSION_SLASH_COMMAND_NAMES.len());
      for name in SESSION_SLASH_COMMAND_NAMES {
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

/// The `/help` text: the core's answer to a lone `/` (laws
/// `gateway_commands_lone_slash`, `gateway_commands_more_example`), so the command
/// list has one copy, in the Bend model.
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

/// An optional argument of the reply: `/model N`, `/reasoning <level>`,
/// `/model all N`.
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
