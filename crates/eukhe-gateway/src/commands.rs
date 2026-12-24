use eukhe_bend::wire::{Reader, WireError};
use eukhe_bend::{decide, expect_core, Entry};
use eukhe_types::slash_commands::SESSION_SLASH_COMMAND_NAMES;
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
        0 => Parsed::Command(match reader.tag_of(15, "a phone command")? {
          0 => PhoneCommand::Help,
          1 => PhoneCommand::Sessions,
          2 => PhoneCommand::Use(reader.str()?.to_owned()),
          3 => PhoneCommand::Latest,
          4 => PhoneCommand::New,
          5 => PhoneCommand::Stop,
          6 => PhoneCommand::Status,
          7 => PhoneCommand::Memory,
          8 => PhoneCommand::Model(maybe_str(reader)?),
          9 => PhoneCommand::Reasoning(maybe_str(reader)?),
          10 => PhoneCommand::ModelAll(maybe_str(reader)?),
          11 => PhoneCommand::Restart,
          12 => PhoneCommand::Effects,
          13 => PhoneCommand::Undo,
          14.. => PhoneCommand::Diff(match reader.tag_of(2, "a diff scope")? {
            0 => DiffScope::Turn,
            1.. => DiffScope::All,
          }),
        }),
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
mod tests {
  use super::*;

  #[test]
  fn the_core_parses_phone_messages() {
    assert_eq!(
      [
        parse("/help"),
        parse("/dynamic-workflow --size large review the repo"),
        parse("/compact"),
        parse("/rules"),
        parse("/use 3"),
        parse("/hlep"),
      ],
      [
        Parsed::Command(PhoneCommand::Help),
        Parsed::Prompt,
        Parsed::Prompt,
        Parsed::Prompt,
        Parsed::Command(PhoneCommand::Use("3".to_string())),
        Parsed::Answer(
          "No command /hlep. Did you mean /help?\nNot sent to the agent. Send / for all commands."
            .to_string()
        ),
      ]
    );
  }

  #[test]
  fn model_and_reasoning_parse_with_and_without_arguments() {
    let model_usage =
      "Usage: /model [all] [N] - Show the models; N switches to one; all N uses it for every role.";
    assert_eq!(
      [
        parse("/model"),
        parse("/model 2"),
        parse("/reasoning"),
        parse("/reasoning high"),
        parse("/model 2 3"),
        parse("/reasoning low extra"),
        parse("/model all"),
        parse("/model all 3"),
        parse("/model all 3 4"),
      ],
      [
        Parsed::Command(PhoneCommand::Model(None)),
        Parsed::Command(PhoneCommand::Model(Some("2".to_string()))),
        Parsed::Command(PhoneCommand::Reasoning(None)),
        Parsed::Command(PhoneCommand::Reasoning(Some("high".to_string()))),
        Parsed::Answer(model_usage.to_string()),
        Parsed::Answer(
          "Usage: /reasoning [level] - Show the thinking level; a level sets it.".to_string()
        ),
        Parsed::Command(PhoneCommand::ModelAll(None)),
        Parsed::Command(PhoneCommand::ModelAll(Some("3".to_string()))),
        Parsed::Answer(model_usage.to_string()),
      ]
    );
  }

  #[test]
  fn restart_takes_no_arguments() {
    assert_eq!(
            [parse("/restart"), parse("/restart now")],
            [
                Parsed::Command(PhoneCommand::Restart),
                Parsed::Answer(
                    "Usage: /restart - Restart the gateway on the installed eukhe version (applies a downloaded update)."
                        .to_string()
                ),
            ]
        );
  }

  #[test]
  fn effects_undo_and_diff_parse() {
    let diff_usage = "Usage: /diff [all] - Show what changed since the last prompt started; all: since the first prompt.";
    assert_eq!(
      [
        parse("/effects"),
        parse("/Undo"),
        parse("/diff"),
        parse("/diff all"),
        parse("/diff ALL"),
        parse("/undo now"),
        parse("/effects x"),
      ],
      [
        Parsed::Command(PhoneCommand::Effects),
        Parsed::Command(PhoneCommand::Undo),
        Parsed::Command(PhoneCommand::Diff(DiffScope::Turn)),
        Parsed::Command(PhoneCommand::Diff(DiffScope::All)),
        Parsed::Answer(diff_usage.to_string()),
        Parsed::Answer(
          "Usage: /undo - Restore the workspace to the start of the last prompt.".to_string()
        ),
        Parsed::Answer(
          "Usage: /effects - Show the irreversible effects this session ran.".to_string()
        ),
      ]
    );
  }
}
