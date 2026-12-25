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
