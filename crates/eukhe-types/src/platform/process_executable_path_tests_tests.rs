use super::*;

#[test]
fn own_pid_resolves_and_zero_does_not() {
  let resolved =
    process_executable_path(std::process::id()).expect("the own pid's executable must resolve");
  let current = std::env::current_exe().expect("current_exe");
  let resolved_name = resolved
    .file_name()
    .map_or(String::new(), |name| name.to_string_lossy().to_string());
  let current_name = current
    .file_name()
    .map_or(String::new(), |name| name.to_string_lossy().to_string());
  assert_eq!(
    resolved_name, current_name,
    "the own pid must resolve to the running executable ({resolved:?} vs {current:?})"
  );
  assert_eq!(process_executable_path(0), None);
}
