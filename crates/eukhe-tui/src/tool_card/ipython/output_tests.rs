use super::*;
#[test]
fn split_traceback_parts() {
  let (output, traceback) = split_traceback(
    "before\nTraceback (most recent call last):\n  File x\nValueError: boom",
    None,
  )
  .unwrap();
  assert_eq!(output, "before");
  assert!(traceback.starts_with("Traceback"));
  assert!(traceback.ends_with("boom"));
}
