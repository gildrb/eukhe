use std::io::ErrorKind;
use std::path::Path;

const SHOWN_MARKER: &str = "kernel-unavailable-shown";

#[must_use]
pub fn first_showing(state_dir: &Path) -> bool {
  let marker = state_dir.join(SHOWN_MARKER);
  match std::fs::OpenOptions::new()
    .write(true)
    .create_new(true)
    .open(&marker)
  {
    Ok(_) => true,
    Err(error) if error.kind() == ErrorKind::AlreadyExists => false,
    Err(error) => {
      tracing::warn!(%error, marker = %marker.display(), "kernel notice marker not written");
      true
    }
  }
}

pub fn forget(state_dir: &Path) {
  let marker = state_dir.join(SHOWN_MARKER);
  match std::fs::remove_file(&marker) {
    Ok(()) => {}
    Err(error) if error.kind() == ErrorKind::NotFound => {}
    Err(error) => {
      tracing::warn!(%error, marker = %marker.display(), "kernel notice marker not removed");
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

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

  #[test]
  fn a_marker_that_cannot_be_written_still_shows() {
    let dir = tempfile::TempDir::new().expect("state dir");
    let missing = dir.path().join("missing");
    assert!(first_showing(&missing));
    assert!(first_showing(&missing));
    forget(&missing);
  }
}
