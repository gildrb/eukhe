use super::*;

fn seed_of(args: &[&str]) -> Option<AcceptanceSeed> {
  let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
  acceptance_seed(&crate::args::parse_args(&args))
}

/// The intent judge joins the `--accept-*` checks unless
/// `--accept-no-intent`; `--accept-intent` alone verifies by intent;
/// no flag sets no checks.
#[test]
fn acceptance_flags_seed_the_checks_with_the_intent_judge() {
  let command = CheckSpec::Command {
    command: "true".to_owned(),
    expect: 0,
    timeout_ms: None,
    protect: Vec::new(),
    strength: None,
  };
  assert_eq!(
    seed_of(&["-p", "--accept-cmd", "true", "go"]).map(|seed| seed.specs()),
    Some(vec![command.clone(), CheckSpec::intent()])
  );
  assert_eq!(
    seed_of(&["-p", "--accept-cmd", "true", "--accept-no-intent", "go"]).map(|seed| seed.specs()),
    Some(vec![command])
  );
  assert_eq!(
    seed_of(&["-p", "--accept-intent", "go"]).map(|seed| seed.specs()),
    Some(vec![CheckSpec::intent()])
  );
  assert_eq!(seed_of(&["-p", "go"]), None);
}

/// `--system-prompt-file ./missing.md` is an error, never the path as
/// prompt text.
#[test]
fn a_missing_system_prompt_file_is_an_error() {
  let cwd = tempfile::tempdir().expect("tempdir");
  let parsed = crate::args::parse_args(&[
    "--system-prompt-file".to_string(),
    "./missing.md".to_string(),
  ]);
  let path = cwd.path().join("./missing.md");
  let io_error = std::fs::File::open(&path).expect_err("the file is missing");
  let Err(error) = runtime_config_from_args(
    &parsed,
    cwd.path().to_path_buf(),
    cwd.path().join("agent"),
    None,
    AppMode::Print,
  ) else {
    panic!("a missing prompt file is an error");
  };
  assert_eq!(
    error.to_string(),
    format!(
      "--system-prompt-file ./missing.md: cannot read {}: {io_error}",
      path.display()
    )
  );
}

/// The `--budget-*` flags are the limits the principal sets for the
/// session's runs; without one the run sets none.
#[test]
fn budget_flags_become_the_budget_of_the_run() {
  let cwd = tempfile::tempdir().expect("tempdir");
  let budget = |args: &[&str]| {
    let args: Vec<String> = args.iter().map(ToString::to_string).collect();
    runtime_config_from_args(
      &crate::args::parse_args(&args),
      cwd.path().to_path_buf(),
      cwd.path().join("agent"),
      None,
      AppMode::Print,
    )
    .expect("runtime config")
    .budget
  };
  assert_eq!(
    [
      budget(&["--budget-tokens", "200k", "--budget-time", "10m"]),
      budget(&["-p", "hello"]),
    ],
    [
      Some(eukhe_types::budget::RunLimits {
        tokens: Some(eukhe_types::budget::LimitValue::At(200_000)),
        time_ms: Some(eukhe_types::budget::LimitValue::At(600_000)),
        ..Default::default()
      }),
      None,
    ]
  );
}
