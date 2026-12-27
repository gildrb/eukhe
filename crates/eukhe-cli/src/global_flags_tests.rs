use super::*;

fn args(list: &[&str]) -> Vec<String> {
  list.iter().map(std::string::ToString::to_string).collect()
}

fn sets() -> (HashSet<&'static str>, HashSet<&'static str>) {
  let mut public = HashSet::new();
  public.insert("status");
  let mut removed = HashSet::new();
  removed.insert("daemon");
  (public, removed)
}

#[test]
fn rotates_flags_before_command() {
  let (public, removed) = sets();
  let rotated =
    rotate_global_flags_before_command(&args(&["--offline", "status"]), &public, &removed);
  assert_eq!(rotated, args(&["status", "--offline"]));
}

#[test]
fn the_tui_flag_leaves_the_agent_command_and_selector_intact() {
  let command =
    crate::public_command::handle_public_command(&args(&["--tui", "attach", "01a0ab79"]));
  assert_eq!(command.attach_agent.as_deref(), Some("01a0ab79"));
  assert!(crate::args::parse_args(&command.args).tui);
}

#[test]
fn keeps_flags_for_prompt_runs() {
  let (public, removed) = sets();
  let rotated = rotate_global_flags_before_command(&args(&["-p", "status"]), &public, &removed);
  assert_eq!(rotated, args(&["-p", "status"]));
}

#[test]
fn keeps_version_ahead_of_routing() {
  let (public, removed) = sets();
  let rotated =
    rotate_global_flags_before_command(&args(&["--version", "status"]), &public, &removed);
  assert_eq!(rotated, args(&["--version", "status"]));
}

#[test]
fn skips_consumed_flag_values() {
  let (public, removed) = sets();
  let rotated = rotate_global_flags_before_command(
    &args(&["--provider", "status", "status"]),
    &public,
    &removed,
  );
  assert_eq!(rotated, args(&["status", "--provider", "status"]));
}

#[test]
fn extracts_help_path_skipping_flag_values() {
  let path = extract_help_command_path(&args(&["--offline", "status"]), 1);
  assert_eq!(path, Some(args(&["status"])));
  // `help --resume status` asks about nothing: status is the resume selector.
  let path = extract_help_command_path(&args(&["help", "--resume", "status"]), 1);
  assert_eq!(path, Some(Vec::<String>::new()));
  let path = extract_help_command_path(&args(&["help", "--offline", "status"]), 1);
  assert_eq!(path, Some(args(&["status"])));
  let path = extract_help_command_path(&args(&["help", "--", "status"]), 1);
  assert_eq!(path, None);
}
