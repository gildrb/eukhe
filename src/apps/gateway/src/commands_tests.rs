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
    ],
    [
      Parsed::Command(PhoneCommand::Help),
      Parsed::Prompt,
      Parsed::Prompt,
      Parsed::Prompt,
      Parsed::Command(PhoneCommand::Use("3".to_string())),
    ]
  );
  assert!(matches!(parse("/hlep"), Parsed::Answer(reply) if reply.contains("/help")));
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
  for text in ["/model 2 3", "/reasoning low extra", "/model all 3 4"] {
    assert!(matches!(parse(text), Parsed::Answer(_)), "{text}");
  }
  assert_eq!(
    [
      parse("/model"),
      parse("/model 2"),
      parse("/reasoning"),
      parse("/reasoning high"),
      parse("/model all"),
      parse("/model all 3"),
    ],
    [
      Parsed::Command(PhoneCommand::Model(None)),
      Parsed::Command(PhoneCommand::Model(Some("2".to_string()))),
      Parsed::Command(PhoneCommand::Reasoning(None)),
      Parsed::Command(PhoneCommand::Reasoning(Some("high".to_string()))),
      Parsed::Command(PhoneCommand::ModelAll(None)),
      Parsed::Command(PhoneCommand::ModelAll(Some("3".to_string()))),
    ]
  );
}

/// `/restart` takes no argument: alone it is the command, with words
/// its usage line.
#[test]
fn restart_takes_no_arguments() {
  assert_eq!(parse("/restart"), Parsed::Command(PhoneCommand::Restart));
  assert!(matches!(parse("/restart now"), Parsed::Answer(_)));
}

/// `/effects` and `/undo` take no argument, `/diff` none or `all` as
/// written; other words get the usage line.
#[test]
fn effects_undo_and_diff_parse() {
  for text in ["/diff ALL", "/undo now", "/effects x"] {
    assert!(matches!(parse(text), Parsed::Answer(_)), "{text}");
  }
  assert_eq!(
    [
      parse("/effects"),
      parse("/Undo"),
      parse("/diff"),
      parse("/diff all"),
    ],
    [
      Parsed::Command(PhoneCommand::Effects),
      Parsed::Command(PhoneCommand::Undo),
      Parsed::Command(PhoneCommand::Diff(DiffScope::Turn)),
      Parsed::Command(PhoneCommand::Diff(DiffScope::All)),
    ]
  );
}
