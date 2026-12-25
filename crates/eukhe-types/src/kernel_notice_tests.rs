use super::*;

/// Once per install state: the first showing, not the next ones, and
/// again after the kernel was usable in between.
#[test]
fn the_notification_shows_once_until_the_kernel_was_usable_again() {
  let dir = tempfile::TempDir::new().expect("state dir");
  assert!(first_showing(dir.path()), "the first attach shows it");
  assert!(!first_showing(dir.path()), "the second does not");
  assert!(!first_showing(dir.path()));
  forget(dir.path());
  forget(dir.path());
  assert!(first_showing(dir.path()), "gone again: it shows again");
  assert!(!first_showing(dir.path()));
}

/// A state directory that cannot hold the marker never hides the
/// notification.
#[test]
fn a_marker_that_cannot_be_written_still_shows() {
  let dir = tempfile::TempDir::new().expect("state dir");
  let missing = dir.path().join("missing");
  assert!(first_showing(&missing));
  assert!(first_showing(&missing));
  forget(&missing);
}
