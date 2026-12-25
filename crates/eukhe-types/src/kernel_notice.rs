use std::io::ErrorKind;
use std::path::Path;

/// The marker's file name in the agent state directory.
const SHOWN_MARKER: &str = "kernel-unavailable-shown";

/// Whether the notification shows now: true the first time since the
/// kernel was last usable. The marker is created atomically, so two
/// clients attaching at once show one notification. A marker that cannot
/// be written shows the notification: shown twice beats never.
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

/// The kernel is usable: forget the shown notification, so a later loss
/// shows it again.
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
#[path = "kernel_notice_tests.rs"]
mod tests;
