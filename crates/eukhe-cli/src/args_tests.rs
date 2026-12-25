use super::*;

fn parse(args: &[&str]) -> Args {
  let args: Vec<String> = args.iter().map(std::string::ToString::to_string).collect();
  parse_args(&args)
}

fn last_error(args: &Args) -> &str {
  args
    .diagnostics
    .iter()
    .rev()
    .find(|d| d.is_error)
    .map_or_default(|d| d.message.as_str())
}

#[test]
fn unknown_short_option_is_an_error() {
  let parsed = parse(&["-x"]);
  assert_eq!(
    last_error(&parsed),
    "Unknown option: -x. Run \"eukhe help\" for the options."
  );
}

#[test]
fn unknown_long_flag_is_an_error() {
  let parsed = parse(&["--bogus-flag"]);
  assert_eq!(
    last_error(&parsed),
    "Unknown option: --bogus-flag. Run \"eukhe help\" for the options."
  );
  let parsed = parse(&["--bogus-flag", "value"]);
  assert_eq!(
    last_error(&parsed),
    "Unknown option: --bogus-flag. Run \"eukhe help\" for the options."
  );
}

#[test]
fn the_removed_list_models_flag_points_at_model_list() {
  let refusal = "--list-models was removed. Use \"eukhe model list [search]\".";
  let outcome = |args: &[&str]| {
    let parsed = parse(args);
    (
      last_error(&parsed).to_owned(),
      parsed.list_models,
      parsed.messages,
    )
  };
  assert_eq!(
    [
      outcome(&["--list-models"]),
      outcome(&["--list-models", "codex"]),
      outcome(&["--list-models=codex"]),
    ],
    [
      (refusal.to_owned(), None, Vec::new()),
      (refusal.to_owned(), None, Vec::new()),
      (refusal.to_owned(), None, Vec::new()),
    ]
  );
}

#[test]
fn a_close_option_typo_suggests_the_real_one() {
  let parsed = parse(&["--providr"]);
  assert_eq!(
    last_error(&parsed),
    "Unknown option: --providr. Did you mean --provider? Run \"eukhe help\" for the options."
  );
}

#[test]
fn deprecated_multi_letter_shorts_warn_and_apply() {
  let parsed = parse(&["-ns"]);
  assert!(parsed.no_skills);
  assert!(!parsed.diagnostics.iter().any(|d| d.is_error));
  assert!(parsed
    .diagnostics
    .iter()
    .any(|d| !d.is_error && d.message.contains("--no-skills")));
}

#[test]
fn acceptance_flags_collect_the_checks() {
  let parsed = parse(&[
    "-p",
    "--accept-cmd",
    "cargo test --workspace",
    "--accept-cmd",
    "-f done.txt",
    "--accept-judge",
    "the README names the flag",
    "--accept-evidence",
    "cat README.md",
    "--accept-returns",
    "0",
    "fix it",
  ]);
  assert!(!parsed.diagnostics.iter().any(|d| d.is_error));
  assert_eq!(
    (
      parsed.accept_cmds,
      parsed.accept_judges,
      parsed.accept_evidence,
      parsed.accept_returns,
      parsed.messages,
    ),
    (
      vec![
        "cargo test --workspace".to_owned(),
        "-f done.txt".to_owned()
      ],
      vec!["the README names the flag".to_owned()],
      vec!["cat README.md".to_owned()],
      Some(0),
      vec!["fix it".to_owned()],
    )
  );
}

#[test]
fn acceptance_intent_flags_parse() {
  let intent = parse(&["-p", "--accept-intent", "--accept-returns", "1", "fix it"]);
  assert!(!intent.diagnostics.iter().any(|d| d.is_error));
  assert!(intent.accept_intent && !intent.accept_no_intent);
  assert_eq!(intent.accept_returns, Some(1));
  let explicit = parse(&["-p", "--accept-cmd", "true", "--accept-no-intent", "fix it"]);
  assert!(!explicit.diagnostics.iter().any(|d| d.is_error));
  assert!(explicit.accept_no_intent && !explicit.accept_intent);
}

#[test]
fn acceptance_flags_without_a_check_are_refused() {
  assert_eq!(
    last_error(&parse(&["--accept-returns", "2"])),
    "--accept-returns requires --accept-cmd, --accept-judge or --accept-intent"
  );
  assert_eq!(
    last_error(&parse(&["--accept-no-intent"])),
    "--accept-no-intent requires --accept-cmd or --accept-judge"
  );
  assert_eq!(
    last_error(&parse(&[
      "--accept-cmd",
      "true",
      "--accept-intent",
      "--accept-no-intent"
    ])),
    "--accept-intent and --accept-no-intent exclude each other"
  );
  assert_eq!(
    last_error(&parse(&["--accept-cmd", "true", "--accept-evidence", "ls"])),
    "--accept-evidence requires --accept-judge"
  );
  assert_eq!(
    last_error(&parse(&[
      "--accept-cmd",
      "true",
      "--accept-returns",
      "many"
    ])),
    "--accept-returns must be a whole number from 0 to u32::MAX (4294967295)"
  );
}

#[test]
fn print_consumes_next_message() {
  let parsed = parse(&["-p", "hello", "world"]);
  assert!(parsed.print);
  assert_eq!(parsed.messages, vec!["hello", "world"]);
}

#[test]
fn resume_accepts_selector_bare_and_equals() {
  assert_eq!(
    parse(&["-r", "abc"]).resume,
    Resume::Selector("abc".to_string())
  );
  assert_eq!(parse(&["--resume", "--verbose"]).resume, Resume::Bare);
  assert_eq!(
    parse(&["--resume=abc"]).resume,
    Resume::Selector("abc".to_string())
  );
  assert_eq!(parse(&["--resume="]).resume, Resume::Bare);
  // A selector starting with - or @ stays bare.
  assert_eq!(parse(&["-r", "-x"]).resume, Resume::Bare);
}

#[test]
fn end_of_options_marker() {
  let parsed = parse(&["--", "-x", "--mode"]);
  assert_eq!(parsed.messages, vec!["-x", "--mode"]);
}

/// A text flag is always text and a file flag is always a file, in
/// the order given.
#[test]
fn prompt_flags_keep_their_input_type() {
  let parsed = parse(&[
    "--system-prompt-file",
    "./SYSTEM.md",
    "--append-system-prompt",
    "./NOTES.md",
    "--append-system-prompt-file",
    "./extra.md",
  ]);
  assert_eq!(
    (parsed.system_prompt, parsed.append_system_prompt),
    (
      Some(SystemPromptInput::File {
        file: PathBuf::from("./SYSTEM.md"),
      }),
      vec![
        SystemPromptInput::Text("./NOTES.md".to_string()),
        SystemPromptInput::File {
          file: PathBuf::from("./extra.md"),
        },
      ],
    )
  );
}

#[test]
fn export_removed_without_internal_marker() {
  let parsed = parse(&["--export", "foo"]);
  assert_eq!(
    last_error(&parsed),
    "--export was removed. Use \"eukhe session export <file> [output]\"."
  );
  let marker: Vec<String> = vec![
    INTERNAL_RUNTIME_COMMAND_MARKER.into(),
    "--export".into(),
    "foo".into(),
  ];
  let parsed = parse_args(&marker);
  assert_eq!(parsed.export.as_deref(), Some("foo"));
}

#[test]
fn goal_is_auto_with_its_task_and_token_limit() {
  let parsed = parse(&["--goal", "ship it", "--goal-token-budget", "5000"]);
  assert!(parsed.autonomous);
  assert_eq!(parsed.messages, vec!["ship it".to_owned()]);
  assert_eq!(parsed.budget.tokens, Some(LimitValue::At(5000)));
  let notes: Vec<&str> = parsed
    .diagnostics
    .iter()
    .map(|d| d.message.as_str())
    .collect();
  assert_eq!(notes, ["--goal is removed: use --auto"]);
  assert!(!parsed.diagnostics.iter().any(|d| d.is_error));
}

#[test]
fn positive_int_rejects_zero_and_text() {
  let parsed = parse(&["--autonomous-max-continuations", "0"]);
  assert_eq!(
    last_error(&parsed),
    "--autonomous-max-continuations must be a positive integer between 1 and u32::MAX (4294967295)"
  );
  let parsed = parse(&["--autonomous-max-continuations", "abc"]);
  assert_eq!(
    last_error(&parsed),
    "--autonomous-max-continuations must be a positive integer between 1 and u32::MAX (4294967295)"
  );
}

#[test]
fn positive_int_rejects_past_the_field_range() {
  // 2**32: the u32 flags reject it out loud instead of silently
  // truncating into the flag's u32 field.
  let parsed = parse(&["--autonomous-max-continuations", "4294967296"]);
  assert_eq!(
    last_error(&parsed),
    "--autonomous-max-continuations must be a positive integer between 1 and u32::MAX (4294967295)"
  );
  // The u64 flags accept the same value.
  let parsed = parse(&["--autonomous-max-tokens", "4294967296"]);
  assert_eq!(parsed.budget.tokens, Some(LimitValue::At(4_294_967_296)));
}

/// The removed `--autonomous-*` flags turn the run on and land on the
/// budget and the checks, each with a note naming its replacement.
#[test]
fn removed_autonomous_flags_are_aliases() {
  let parsed = parse(&[
    "--autonomous-max-turns",
    "7",
    "--autonomous-max-tokens",
    "900",
    "--autonomous-timeout-ms",
    "60000",
    "--autonomous-gate",
    "make check",
    "--autonomous-gate-retries",
    "2",
    "--autonomous-gate-timeout-ms",
    "5000",
  ]);
  let notes: Vec<&str> = parsed
    .diagnostics
    .iter()
    .map(|diagnostic| diagnostic.message.as_str())
    .collect();
  assert_eq!(
            (
                parsed.autonomous,
                parsed.budget,
                parsed.accept_cmds.clone(),
                parsed.autonomous_returns,
                parsed.accept_cmd_timeout_ms,
                notes,
            ),
            (
                true,
                RunLimits {
                    requests: Some(LimitValue::At(7)),
                    tokens: Some(LimitValue::At(900)),
                    time_ms: Some(LimitValue::At(60_000)),
                    ..RunLimits::default()
                },
                vec!["make check".to_owned()],
                Some(2),
                Some(5_000),
                vec![
                    "--autonomous-max-turns is deprecated. Use --budget-requests.",
                    "--autonomous-max-tokens is deprecated. Use --budget-tokens.",
                    "--autonomous-timeout-ms is deprecated. Use --budget-time (90s, 10m, 2h).",
                    "--autonomous-gate is deprecated. Use --accept-cmd.",
                    "--autonomous-gate-retries is deprecated. Use --accept-returns.",
                    "--autonomous-gate-timeout-ms is deprecated: it sets the time limit of each --accept-cmd check.",
                ],
            )
        );
  assert!(parse(&["--auto"]).autonomous);
}

/// The five `--budget-*` flags are the limits the principal sets, each
/// in its stored unit or `unlimited`; a dimension without its flag is
/// unset.
#[test]
fn budget_flags_are_the_limits_of_the_budget() {
  let all = parse(&[
    "--budget-cost",
    "$1.50",
    "--budget-tokens",
    "200k",
    "--budget-time",
    "unlimited",
    "--budget-tool-calls",
    "50",
    "--budget-requests",
    "30",
  ]);
  let one = parse(&["--budget-cost", "unlimited", "-p", "hello"]);
  assert_eq!(
    (
      all.budget,
      all.diagnostics,
      one.budget,
      one.messages,
      parse(&["-p", "hello"]).budget,
    ),
    (
      RunLimits {
        cost_micros: Some(LimitValue::At(1_500_000)),
        tokens: Some(LimitValue::At(200_000)),
        time_ms: Some(LimitValue::Unlimited),
        tool_calls: Some(LimitValue::At(50)),
        requests: Some(LimitValue::At(30)),
      },
      Vec::new(),
      RunLimits {
        cost_micros: Some(LimitValue::Unlimited),
        ..RunLimits::default()
      },
      vec!["hello".to_string()],
      RunLimits::default(),
    )
  );
}

/// A value that is not an amount of its dimension is an error naming
/// the flag and the value, and sets no limit.
#[test]
fn a_bad_budget_value_names_the_flag_and_the_value() {
  let refused: Vec<(RunLimits, String)> = [
    ["--budget-cost", "abc"],
    ["--budget-cost", ".50"],
    ["--budget-tokens", "0"],
    ["--budget-time", "90"],
    ["--budget-tool-calls", "10000000000000"],
    ["--budget-requests", "1.5"],
  ]
  .iter()
  .map(|args| {
    let parsed = parse(args);
    (parsed.budget, last_error(&parsed).to_string())
  })
  .collect();
  let no_limit = RunLimits::default();
  assert_eq!(
    refused,
    [
      (
        no_limit,
        "--budget-cost \"abc\": expected dollars, like 1.50 or $1.50".to_string()
      ),
      (
        no_limit,
        "--budget-cost \".50\": expected dollars, like 1.50 or $1.50".to_string()
      ),
      (
        no_limit,
        "--budget-tokens \"0\": a budget amount is more than zero".to_string()
      ),
      (
        no_limit,
        "--budget-time \"90\": expected a duration, like 90s, 10m or 2h".to_string()
      ),
      (
        no_limit,
        "--budget-tool-calls \"10000000000000\": a budget holds at most 9999999999999 tool calls"
          .to_string()
      ),
      (
        no_limit,
        "--budget-requests \"1.5\": expected a whole number of model requests, like 30".to_string()
      ),
    ]
  );
  assert_eq!(
    last_error(&parse(&["--budget-cost"])),
    "--budget-cost requires a value"
  );
}
