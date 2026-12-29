use super::*;

#[test]
fn capture_trims_stdout_and_reports_failures() {
  let out = run_command_capture("echo", &["-n", " hi "], None, None, &[]).unwrap();
  assert_eq!(out, "hi");
  let error =
    run_command_capture("sh", &["-c", "echo boom >&2; exit 3"], None, None, &[]).unwrap_err();
  assert_eq!(
    error.to_string(),
    "sh -c echo boom >&2; exit 3 failed with code 3: boom"
  );
}

#[test]
fn capture_times_out() {
  let error =
    run_command_capture("sleep", &["5"], None, Some(Duration::from_millis(200)), &[]).unwrap_err();
  assert_eq!(error.to_string(), "sleep 5 timed out after 200ms");
}
