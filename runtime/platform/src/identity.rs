use std::path::Path;

use eukhe_types::daemon::SocketIdentity;

#[must_use]
pub fn socket_identity(path: &Path) -> Option<SocketIdentity> {
  use std::os::unix::fs::MetadataExt;
  if let Some(listener) = super::endpoints::listening_abstract(path) {
    return Some(SocketIdentity {
      dev: 0,
      ino: listener.inode,
    });
  }
  let metadata = std::fs::symlink_metadata(path).ok()?;
  Some(SocketIdentity {
    dev: metadata.dev(),
    ino: metadata.ino(),
  })
}

#[cfg(test)]
#[path = "identity_tests.rs"]
mod tests;
