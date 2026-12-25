use super::*;

/// A `/loop` command once its condition is classified.
#[derive(Debug, PartialEq, Eq)]
enum Parsed {
  Stop,
  Status,
  Enter {
    limit: Option<LoopLimit>,
    condition: Option<LoopCondition>,
    prompt: Option<String>,
  },
}

/// Parse `args` and classify its condition, the shell finding exactly
/// the words `true`, `test`, `bun` and `node`.
fn parse(args: &str) -> Result<Parsed, String> {
  Ok(match parse_loop_command(args)? {
    LoopCommand::Stop => Parsed::Stop,
    LoopCommand::Status => Parsed::Status,
    LoopCommand::Enter {
      limit,
      condition: None,
      prompt,
    } => Parsed::Enter {
      limit,
      condition: None,
      prompt,
    },
    LoopCommand::Enter {
      limit,
      condition: Some(arg),
      prompt,
    } => {
      let found = matches!(arg.word.as_str(), "true" | "test" | "bun" | "node");
      let (condition, prompt) = resolve_condition(&arg, prompt, found)?;
      Parsed::Enter {
        limit,
        condition: Some(condition),
        prompt,
      }
    }
  })
}

/// A loop whose condition is `text` in words, and whose prompt is that
/// text too.
#[allow(clippy::unnecessary_wraps)]
fn stated(limit: Option<LoopLimit>, text: &str, until: bool) -> Result<Parsed, String> {
  Ok(Parsed::Enter {
    limit,
    condition: Some(LoopCondition {
      command: text.to_owned(),
      until,
      stated: true,
    }),
    prompt: Some(text.to_owned()),
  })
}

#[allow(clippy::unnecessary_wraps)]
fn enter(
  limit: Option<LoopLimit>,
  condition: Option<(&str, bool)>,
  prompt: Option<&str>,
) -> Result<Parsed, String> {
  Ok(Parsed::Enter {
    limit,
    condition: condition.map(|(command, until)| LoopCondition {
      command: command.to_owned(),
      until,
      stated: false,
    }),
    prompt: prompt.map(str::to_owned),
  })
}

const COUNT_20: Option<LoopLimit> = Some(LoopLimit::Iterations { iterations: 20 });
const TEN_MINUTES: Option<LoopLimit> = Some(LoopLimit::Duration {
  duration_ms: 600_000,
});

/// The reference rows of the loop syntax ("loop limit parsing" and
/// "loop condition parsing"): each argument string, its parse or its
/// message.
#[test]
fn arguments_parse_as_the_reference_rows() {
  let rows: Vec<(&str, Result<Parsed, String>)> = vec![
            ("", enter(None, None, None)),
            (
                "10",
                enter(Some(LoopLimit::Iterations { iterations: 10 }), None, None),
            ),
            ("10min", enter(TEN_MINUTES, None, None)),
            ("10 minutes", enter(TEN_MINUTES, None, None)),
            (
                "1h30m",
                enter(
                    Some(LoopLimit::Duration {
                        duration_ms: 5_400_000,
                    }),
                    None,
                    None,
                ),
            ),
            (
                "3 keep polishing",
                enter(
                    Some(LoopLimit::Iterations { iterations: 3 }),
                    None,
                    Some("keep polishing"),
                ),
            ),
            (
                "10m fix the build",
                enter(TEN_MINUTES, None, Some("fix the build")),
            ),
            ("keep going", enter(None, None, Some("keep going"))),
            (
                "0",
                Err("Loop count must be a positive integer.".to_owned()),
            ),
            ("-1", Err(LOOP_USAGE.to_owned())),
            ("1.5h", Err(LOOP_USAGE.to_owned())),
            ("10x10", Err(LOOP_USAGE.to_owned())),
            (
                "10fortnights",
                Err("Loop duration unit must be seconds, minutes, or hours.".to_owned()),
            ),
            ("10m", enter(TEN_MINUTES, None, None)),
            (
                "2h30min",
                enter(
                    Some(LoopLimit::Duration {
                        duration_ms: 9_000_000,
                    }),
                    None,
                    None,
                ),
            ),
            (
                "10m keep refactoring",
                enter(TEN_MINUTES, None, Some("keep refactoring")),
            ),
            (
                "5 fix the bug",
                enter(
                    Some(LoopLimit::Iterations { iterations: 5 }),
                    None,
                    Some("fix the bug"),
                ),
            ),
            (
                "10 minutes keep going",
                enter(TEN_MINUTES, None, Some("keep going")),
            ),
            ("   ", enter(None, None, None)),
            ("0m", Err("Loop duration must be positive.".to_owned())),
            (
                "20 --until 'bun test' fix the failing tests",
                enter(
                    COUNT_20,
                    Some(("bun test", true)),
                    Some("fix the failing tests"),
                ),
            ),
            (
                "--until 'bun test'",
                enter(None, Some(("bun test", true)), None),
            ),
            (
                "--while 'test -f GO'",
                enter(None, Some(("test -f GO", false)), None),
            ),
            (
                "--until='bun test'",
                enter(None, Some(("bun test", true)), None),
            ),
            (
                "--until \"bun test\"",
                enter(None, Some(("bun test", true)), None),
            ),
            (
                "--until true keep going",
                enter(None, Some(("true", true)), Some("keep going")),
            ),
            ("--until '--foo'", enter(None, Some(("--foo", true)), None)),
            (
                "10 minutes --until \"a  b\" go",
                enter(TEN_MINUTES, Some(("a  b", true)), Some("go")),
            ),
            (
                "10m --until \"a  b\" go",
                enter(TEN_MINUTES, Some(("a  b", true)), Some("go")),
            ),
            (
                "--until 'bun test",
                Err("--until has an unterminated quote.".to_owned()),
            ),
            (
                "--until 'a' --while 'b'",
                Err("Use only one of --while or --until.".to_owned()),
            ),
            (
                "keep going --until it works",
                enter(None, None, Some("keep going --until it works")),
            ),
            (
                "--until \"node -e \\\"process.exit(0)\\\"\" fix it",
                enter(
                    None,
                    Some(("node -e \"process.exit(0)\"", true)),
                    Some("fix it"),
                ),
            ),
            (
                "--while \"test \\\"$READY\\\" = yes\" continue",
                enter(
                    None,
                    Some(("test \"$READY\" = yes", false)),
                    Some("continue"),
                ),
            ),
            (
                "--until 'bun test'\nfix the tests",
                enter(None, Some(("bun test", true)), Some("fix the tests")),
            ),
            // The owner's message: a condition in words, never the
            // command `you`.
            (
                "--until you should definitely be iterating on that skill until it works reliably. you should and could test this out on the https://github.com/gildrb/dotfiles repository.",
                stated(
                    None,
                    "you should definitely be iterating on that skill until it works reliably. you should and could test this out on the https://github.com/gildrb/dotfiles repository.",
                    true,
                ),
            ),
            (
                "20 --until the tests pass and the README says so",
                stated(COUNT_20, "the tests pass and the README says so", true),
            ),
            (
                "--while the build is still red",
                stated(None, "the build is still red", false),
            ),
            (
                "--until=everything is green",
                stated(None, "everything is green", true),
            ),
            (
                "--until it's done, keep fixing \"edge\" cases",
                stated(None, "it's done, keep fixing \"edge\" cases", true),
            ),
            (
                "--until test -f DONE keep going",
                enter(None, Some(("test", true)), Some("-f DONE keep going")),
            ),
            ("--stop", Ok(Parsed::Stop)),
            ("--status", Ok(Parsed::Status)),
        ];
  for (args, expected) in rows {
    assert_eq!(parse(args), expected, "/loop {args}");
  }
}

/// The malformed-flag rows: the message names the flag and the fix.
#[test]
fn malformed_flags_are_refused_naming_the_fix() {
  let needs = "needs a condition: a quoted command";
  let rows = [
    ("--until --while 'bun test'", needs),
    ("--until -f GO keep going", needs),
    ("--until", needs),
    ("--until ''", needs),
    ("--untl 'bun test'", "Unknown /loop flag --untl"),
    ("--until-ish 'bun test'", "Unknown /loop flag --until-ish"),
    ("--until123 fix", "Unknown /loop flag --until123"),
    ("--until, keep going", "Unknown /loop flag --until,"),
    ("--stop now", "Unknown /loop flag --stop"),
  ];
  for (args, part) in rows {
    let error = parse_loop_command(args).expect_err(args);
    assert!(error.contains(part), "/loop {args}: {error}");
  }
}

fn ended(condition: LoopCondition, evidence: LoopEvidence, output: &str) -> LoopDoc {
  let mut doc = LoopDoc::default();
  doc.state.condition = Some(condition);
  doc.state.last_check = Some(eukhe_types::loop_mode::LoopCheck {
    iteration: 1,
    evidence,
  });
  doc.check_output = Some(output.to_owned());
  doc
}

/// The lines of a stated condition name the judge, never a command;
/// a command that is not found says so plainly.
#[test]
fn the_lines_name_who_decided() {
  let words = LoopCondition {
    command: "the tests pass".to_owned(),
    until: true,
    stated: true,
  };
  let mut doc = LoopDoc::default();
  doc.state.condition = Some(words.clone());
  doc.state.prompt = "the tests pass".to_owned();
  assert_eq!(
            enabled_message(&doc),
            "Loop on: repeats after each turn until a model judge finds this met: \"the tests pass\". Esc suspends the ongoing loop; /loop again to disable."
        );
  assert_eq!(describe_condition(&words), "until (judged): the tests pass");
  assert_eq!(
            end_message(
                &ended(
                    words.clone(),
                    LoopEvidence::Ruled { met: true },
                    "the diff adds the test and the answer shows it green"
                ),
                LoopEnd::Satisfied
            ),
            "Loop done: a model judge found the condition met (the diff adds the test and the answer shows it green)."
        );
  assert_eq!(
    end_message(
      &ended(words, LoopEvidence::Unruled, "the judge's request failed"),
      LoopEnd::CheckBroke
    ),
    "Loop stopped: the judge could not decide (the judge's request failed)."
  );
  let you = LoopCondition {
    command: "you".to_owned(),
    until: true,
    stated: false,
  };
  assert_eq!(
    end_message(
      &ended(
        you,
        LoopEvidence::Exited { code: 127 },
        "bash: line 1: you: command not found"
      ),
      LoopEnd::CheckBroke
    ),
    "Loop stopped: the condition command `you` could not run (exit 127: command not found)."
  );
}
