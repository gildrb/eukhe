use super::*;

fn args(values: &[&str]) -> Vec<String> {
  values
    .iter()
    .map(std::string::ToString::to_string)
    .collect()
}

#[test]
fn routes_the_incident_command_with_parsed_window_options() {
  let result = handle_public_command(&args(&[
    "incident",
    "--since",
    "20:02",
    "--until=21:00",
    "--session",
    "abc",
  ]));
  assert!(result.handled);
  assert_eq!(result.exit_code, None);
  assert_eq!(result.args, [] as [std::string::String; 0]);
}

#[test]
fn rejects_unknown_incident_options_with_usage_guidance() {
  let result = handle_public_command(&args(&["incident", "--json"]));
  assert!(result.handled);
  assert_eq!(result.exit_code, Some(2));
}

#[test]
fn rejects_an_unordered_incident_window_with_usage_guidance() {
  let result = handle_public_command(&args(&[
    "incident",
    "--since",
    "2026-09-10T20:30",
    "--until",
    "2026-09-10T20:00",
  ]));
  assert!(result.handled);
  assert_eq!(result.exit_code, Some(2));
}

#[test]
fn rejects_a_bad_incident_time_with_usage_guidance() {
  let result = handle_public_command(&args(&["incident", "--since", "yesterday"]));
  assert!(result.handled);
  assert_eq!(result.exit_code, Some(2));
}

/// `eukhe acp` is `--mode acp`; the other flags ride along, a second
/// mode is a usage error.
#[test]
fn acp_is_the_acp_mode() {
  let outcomes = [
    handle_public_command(&args(&["acp"])),
    handle_public_command(&args(&["acp", "--no-session"])),
    handle_public_command(&args(&["acp", "--mode", "rpc"])),
  ]
  .map(|result| (result.handled, result.args, result.exit_code));
  assert_eq!(
    outcomes,
    [
      (false, args(&["--mode", "acp"]), None),
      (false, args(&["--mode", "acp", "--no-session"]), None),
      (true, Vec::new(), Some(2)),
    ]
  );
}
