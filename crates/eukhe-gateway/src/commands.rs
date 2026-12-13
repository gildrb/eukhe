//! The phone commands and what one text message means to the gateway: a
//! command, an answer the gateway sends itself, or a prompt for the agent.
//! Signal has no command menu, so a lone `/` lists the commands, a prefix
//! lists the commands it starts, and a near miss names the closest. The
//! compiled Bend core decides (`bend/gateway_commands.bend`, entry
//! `bend/ffi_gateway_commands.bend`, laws `laws/gateway_commands.bend`),
//! and holds the one copy of the command list; this file sends the text
//! with the session command names and reads the meaning.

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
mod tests {
    use super::*;

    /// The meaning comes from the compiled core, with Rust's session
    /// command names: a command, a session command, `/use` with its
    /// argument, a near miss.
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

    /// `/model` takes no argument, one, or `all` and one; `/reasoning`
    /// none or one; a wrong argument count gets the usage line, never the
    /// agent.
    #[test]
    fn model_and_reasoning_parse_with_and_without_arguments() {
        let model_usage = "Usage: /model [all] [N] - Show the models; N switches to one; all N uses it for every role.";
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
                    "Usage: /reasoning [level] - Show the thinking level; a level sets it."
                        .to_string()
                ),
                Parsed::Command(PhoneCommand::ModelAll(None)),
                Parsed::Command(PhoneCommand::ModelAll(Some("3".to_string()))),
                Parsed::Answer(model_usage.to_string()),
            ]
        );
    }

    /// `/restart` takes no argument: alone it is the command, with words
    /// its usage line.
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

    /// `/effects` and `/undo` take no argument, `/diff` none or `all` as
    /// written; other words get the usage line.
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
                    "Usage: /undo - Restore the workspace to the start of the last prompt."
                        .to_string()
                ),
                Parsed::Answer(
                    "Usage: /effects - Show the irreversible effects this session ran.".to_string()
                ),
            ]
        );
    }
}
