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

#[test]
fn shows_incident_in_the_top_level_command_list() {
  assert!(format_top_level_help().contains("incident"));
}

#[test]
fn the_incident_help_matches_the_ts_spec() {
  let help = format_command_help(&["incident"]).expect("the incident spec");
  assert!(
    help.contains("Reconstruct a daemon incident from its logs"),
    "{help}"
  );
  assert!(
    help.contains(
      "--since <TIME>  Window start (ISO date/time, date, or HH:MM today; default: 24h ago)"
    ),
    "{help}"
  );
  assert!(
    help.contains("Times without a timezone are read as UTC"),
    "{help}"
  );
}

/// `effects` is a public command with its `resolve` subcommand, both
/// with their usage.
#[test]
fn the_effects_help_names_both_commands() {
  assert!(public_command_names().contains(&"effects"));
  let help = format_command_help(&["effects"]).expect("the effects spec");
  assert!(
    help.starts_with("Usage:\n  eukhe effects [<agent>] [--json]"),
    "{help}"
  );
  assert!(
    help.contains("resolve  Correct a step treated as not run after checking whether it ran"),
    "{help}"
  );
  let resolve = format_command_help(&["effects", "resolve"]).expect("the resolve spec");
  assert!(
    resolve.starts_with("Usage:\n  eukhe effects resolve <id> <ran|not-run> [<agent>] [--json]"),
    "{resolve}"
  );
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
