use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::path::Path;

/// `result` read as an absent entry when the OS says nothing is there
/// (`NotFound`); every other failure stays an error. One owner for the
/// repeated "missing is not a failure" question, so callers never restate
/// the error-kind test.
///
/// # Errors
///
/// Every OS error except `NotFound`.
pub fn missing<T>(result: io::Result<T>) -> io::Result<Option<T>> {
  match result {
    Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
    other => other.map(Some),
  }
}

/// [`missing`] with the absent entry replaced by `value`.
///
/// # Errors
///
/// Every OS error except `NotFound`.
pub fn or_missing<T>(result: io::Result<T>, value: T) -> io::Result<T> {
  missing(result).map(|found| found.unwrap_or(value))
}

/// fsync a directory so a completed rename inside it survives a crash.
///
/// # Errors
///
/// Returns an error when the directory cannot be opened or synced.
pub fn sync_directory(path: &Path) -> io::Result<()> {
  File::open(path)?.sync_all()
}

/// Flush one file's written bytes with a plain `fsync(2)`; std's
/// `sync_data`/`sync_all` take the `F_FULLFSYNC` barrier on Apple, which
/// costs a drive-cache flush per append row.
///
/// # Errors
///
/// Returns the OS error when the sync fails.
pub fn fsync(file: &File) -> io::Result<()> {
  nix::unistd::fsync(file.as_raw_fd()).map_err(io::Error::from)
}

/// Rename `from` to `to` only when nothing is at `to`: the check and the
/// rename are one step of the kernel (`renameat2` `RENAME_NOREPLACE` on
/// Linux, `renameatx_np` `RENAME_EXCL` on macOS), so a rename never
/// replaces an entry, even an empty directory that appeared meanwhile.
///
/// # Errors
///
/// `AlreadyExists` when an entry is at `to`; else the OS error (also on a
/// file system that cannot rename without replacement).
pub fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
  rustix::fs::renameat_with(
    rustix::fs::CWD,
    from,
    rustix::fs::CWD,
    to,
    rustix::fs::RenameFlags::NOREPLACE,
  )
  .map_err(io::Error::from)
}
