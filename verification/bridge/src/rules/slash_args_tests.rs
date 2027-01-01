use super::*;

/// The answers come from the compiled core: a task, `/autonomous` read
/// as `/auto` with named limits (the others unlimited), the `/goal`
/// pointer whatever its args, quoted words.
#[test]
fn the_core_reads_slash_command_arguments() {
  let on = AutoArgs::On(AutonomousOptions {
    max_continuations: Some(Limit::Unlimited),
    max_turns: Some(Limit::Value(5)),
    max_tokens: Some(Limit::Unlimited),
    timeout_ms: Some(Limit::Unlimited),
    gates: Some(GateOptions {
      commands: Some(vec!["npm test".to_string()]),
      max_retries: None,
      timeout_ms: None,
    }),
    subagent_keep_alive_ms: None,
  });
  assert_eq!(
    [
      auto(AutoName::Auto, "fix the 'red build'"),
      auto(AutoName::Autonomous, "on --max-turns 5 --gate 'npm test'"),
    ],
    [
      AutoArgs::Task {
        text: "fix the 'red build'".to_string(),
      },
      on,
    ]
  );
  assert_eq!(
    [goal_pointer(""), goal_pointer("--budget 5000 keep going")],
    ["/goal is removed: use /auto", "/goal is removed: use /auto"]
  );
  assert_eq!(words("a \"b c\" ''"), ["a", "b c", ""]);
}

#[test]
fn enabled_commands_preserve_the_task_after_the_separator() {
  for name in [AutoName::Auto, AutoName::Autonomous] {
    for (args, text) in [
      ("on fix it", "fix it"),
      ("\tEnable\n  '修复'  🦀\n--gate\t", "'修复'  🦀\n--gate\t"),
      ("ENABLED\u{2003}--\t --max-turns 5", "--max-turns 5"),
      ("on -- off", "off"),
    ] {
      assert_eq!(
        auto_command(name, args),
        AutoArgs::Task { text: text.into() }
      );
      assert!(matches!(auto(name, args), AutoArgs::Error(_)));
    }
  }
}

#[test]
fn command_controls_and_budget_flags_keep_the_strict_grammar() {
  let name = AutoName::Autonomous;
  for args in ["on", "on --max-turns 5 --gate 'npm test'", "on '--gate=ls'"] {
    assert!(matches!(auto_command(name, args), AutoArgs::On(_)));
  }
  for args in [
    "status extra",
    "off extra",
    "on --",
    "on -x",
    "on --unknown",
    "on --max-turns 5 extra",
  ] {
    assert!(matches!(auto_command(name, args), AutoArgs::Error(_)));
  }
}
