use std::path::Path;
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
  modified: Option<SystemTime>,
  len: u64,
}

#[must_use]
pub fn stamp(path: &Path) -> Option<FileStamp> {
  let metadata = std::fs::metadata(path).ok()?;
  Some(FileStamp {
    modified: metadata.modified().ok(),
    len: metadata.len(),
  })
}
