use super::*;

/// The meaning comes from the compiled core, with Rust's session
/// command names: a command, a session command, `/use` with its
/// argument, a near miss.
#[test]
fn the_core_parses_phone_messages() {
  assert_eq!(
    [
      parse("/help"),
      parse("/workflow --size large review the repo"),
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
fn bare_session_commands_and_aliases_reach_the_prompt() {
  for text in [
    "/workflow",
    "/swarm",
    "/autonomous",
    "/auto",
    "/autoresearch",
    "/research",
  ] {
    assert_eq!(parse(text), Parsed::Prompt, "{text}");
  }
  for text in ["/wf", "/dynamic-workflow", "/clear"] {
    assert!(matches!(parse(text), Parsed::Answer(_)), "{text}");
  }
}

/// `/model` takes no argument, one, or `all` and one; `/reasoning`
/// none or one; a wrong argument count gets the usage line, never the
/// agent.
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
        "Usage: /undo - Restore the workspace to the start of the last prompt.".to_string()
      ),
      Parsed::Answer(
        "Usage: /effects - Show the irreversible effects this session ran.".to_string()
      ),
    ]
  );
}
