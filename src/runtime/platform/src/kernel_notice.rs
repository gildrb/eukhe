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
#[path = "kernel_notice_tests.rs"]
mod tests;
